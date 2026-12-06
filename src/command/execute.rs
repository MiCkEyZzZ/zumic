//! Command abstraction and dispatch for Zumic.
//!
//! This module defines [`CommandExecute`] for uniform command execution and
//! [`Command`] as an enum containing the supported command implementations.
//! Together, they provide a common interface for dispatching client requests.

use super::{
    pubsub::{PSubscribeCommand, PUnsubscribeCommand},
    AppendCommand, AuthCommand, BitCountCommand, BitOpCommand, BitPosCommand, DecrByCommand,
    DecrCommand, DelCommand, ExistsCommand, FlushDbCommand, GeoAddCommand, GeoPosCommand,
    GeoRadiusByMemberCommand, GeoRadiusCommand, GetBitCommand, GetCommand, GetDistCommand,
    GetRangeCommand, HDelCommand, HExistsCommand, HGetAllCommand, HGetCommand, HIncrByCommand,
    HIncrByFloatCommand, HKeysCommand, HLenCommand, HRandFieldCommand, HSetCommand, HValsCommand,
    HmGetCommand, IncrByCommand, IncrByFloatCommand, IncrCommand, LLenCommand, LPopCommand,
    LPushCommand, LRangeCommand, LRemCommand, LSetCommand, MGetCommand, MSetCommand, PfAddCommand,
    PfCountCommand, PfMergeCommand, RPopCommand, RPushCommand, RenameCommand, RenameNxCommand,
    SAddCommand, SCardCommand, SDiffCommand, SInterCommand, SIsMemberCommand, SMembersCommand,
    SPopCommand, SRandMemberCommand, SRemCommand, SUnionCommand, SetBitCommand, SetCommand,
    SetFloatCommand, SetNxCommand, StrLenCommand, XAckCommand, XAddCommand, XDelCommand,
    XGroupCreateCommand, XLenCommand, XRangeCommand, XReadCommand, XRevRangeCommand, XTrimCommand,
    ZAddCommand, ZCardCommand, ZCountCommand, ZIncrByCommand, ZRangeCommand, ZRankCommand,
    ZRemCommand, ZRevRangeCommand, ZRevRankCommand, ZScoreCommand,
};
use crate::{
    command::{
        pubsub::{PubSubCommand, PublishCommand, SubscribeCommand, UnsubscribeCommand},
        record_command_processed, BgSaveCommand, DbSizeCommand, EchoCommand, InfoCommand,
        PingCommand, SaveCommand, SelectCommand, ShutdownCommand, SlowLogCommand, TimeCommand,
        TsAddCommand, TsCreateCommand, TsDelCommand, TsGetCommand, TsRangeCommand,
    },
    logging::slow_log::SlowQueryTracker,
    StorageEngine, StoreError, Value,
};

/// Executes commands while attaching client and routing context to slow-query
/// records.
pub struct CommandExecutor {
    /// Optional client address associated with the command execution
    pub client_addr: Option<String>,

    /// Optional cluster slot identifier associated with the command execution
    pub slot_id: Option<u16>,
}

/// Defines the common execution interface implemented by command types.
pub trait CommandExecute: std::fmt::Debug {
    /// Executes the command against the supplied storage engine.
    ///
    /// # Errors
    ///
    /// - `Err(StoreError)` — if execution fails, for example because of a type
    ///   mismatch, a missing required key, or a storage failure.
    fn execute(
        &self,
        store: &mut StorageEngine,
    ) -> Result<Value, StoreError>;

    /// Returns the command name used for logging.
    fn command_name(&self) -> &'static str {
        "UNKNOWN"
    }

    /// Returns the primary key associated with the command, if available, for
    /// logging.
    fn command_key(&self) -> Option<&[u8]> {
        None
    }
}

/// Represents the commands supported by Zumic.
#[derive(Debug)]
pub enum Command {
    /// Sets a key to a value.
    Set(SetCommand),
    /// Retrieves the value associated with a key.
    Get(GetCommand),
    /// Sets a key only if it does not exist.
    SetNx(SetNxCommand),
    /// Sets multiple key-value pairs.
    MSet(MSetCommand),
    /// Retrieves values for multiple keys.
    MGet(MGetCommand),
    /// Returns the length of a string value.
    Strlen(StrLenCommand),
    /// Appends data to a string value.
    Append(AppendCommand),
    /// Retrieves a substring by index range.
    GetRange(GetRangeCommand),
    /// Deletes keys.
    Del(DelCommand),
    /// Checks whether keys exist.
    Exists(ExistsCommand),
    /// Renames a key.
    Rename(RenameCommand),
    /// Renames a key only if the destination does not exist.
    Renamenx(RenameNxCommand),
    /// Removes all keys from the selected database.
    Flushdb(FlushDbCommand),
    /// Increments an integer value.
    Incr(IncrCommand),
    /// Increments an integer value by a specified amount.
    Incrby(IncrByCommand),
    /// Decrements an integer value.
    Decr(DecrCommand),
    /// Decrements an integer value by a specified amount.
    Decrby(DecrByCommand),
    /// Increments a numeric value by a floating-point amount.
    Incrbyfloat(IncrByFloatCommand),
    /// Decrements a numeric value by a floating-point amount.
    Decrbyfloat(DecrByCommand),
    /// Sets a floating-point value.
    Setfloat(SetFloatCommand),
    /// Sets a hash field.
    HSet(HSetCommand),
    /// Retrieves a hash field.
    HGet(HGetCommand),
    /// Retrieves multiple hash fields.
    HmGet(HmGetCommand),
    /// Deletes hash fields.
    HDel(HDelCommand),
    /// Checks whether a hash field exists.
    HExists(HExistsCommand),
    /// Returns the number of hash fields.
    HLen(HLenCommand),
    /// Returns hash field names.
    HKeys(HKeysCommand),
    /// Returns hash field values.
    HVals(HValsCommand),
    /// Retrieves all hash fields and values.
    HGetall(HGetAllCommand),
    /// Retrieves random hash fields.
    HRandField(HRandFieldCommand),
    /// Increments a hash field by an integer amount.
    HIncrBy(HIncrByCommand),
    /// Increments a hash field by a floating-point amount.
    HIncrByFloat(HIncrByFloatCommand),
    /// Adds elements to a [`HyperLogLog`].
    HPfAdd(PfAddCommand),
    /// Estimates the cardinality of [`HyperLogLog`].
    HPfCount(PfCountCommand),
    /// Merges [`HyperLogLog`].
    HPfMerge(PfMergeCommand),
    /// Adds members to a set.
    SAdd(SAddCommand),
    /// Removes members from a set.
    SRem(SRemCommand),
    /// Returns the number of set members.
    SCard(SCardCommand),
    /// Retrieves all set members.
    SMembers(SMembersCommand),
    /// Checks whether a member belongs to a set.
    SIsmember(SIsMemberCommand),
    /// Retrieves random set members.
    SRandMember(SRandMemberCommand),
    /// Removes and retrieves random set members.
    SPop(SPopCommand),
    /// Computes the intersection of sets.
    SInter(SInterCommand),
    /// Computes the union of sets.
    SUnion(SUnionCommand),
    /// Computes the difference between sets.
    SDiff(SDiffCommand),
    /// Adds a member with a score to a sorted set.
    ZAdd(ZAddCommand),
    /// Removes a member from a sorted set.
    ZRem(ZRemCommand),
    /// Retrieves sorted set members by ascending score.
    ZRange(ZRangeCommand),
    /// Retrieves a member's score.
    ZScore(ZScoreCommand),
    /// Returns the number of sorted set members.
    ZCard(ZCardCommand),
    /// Retrieves sorted set members by descending score.
    ZRevrange(ZRevRangeCommand),
    /// Retrieves a member's ascending rank.
    ZRank(ZRankCommand),
    /// Retrieves a member's descending rank.
    ZRevRank(ZRevRankCommand),
    /// Counts sorted set members within a score range.
    ZCount(ZCountCommand),
    /// Increments a sorted set member's score.
    ZIncrBy(ZIncrByCommand),
    /// Sets a list element by index.
    LSet(LSetCommand),
    /// Removes matching list elements.
    LRem(LRemCommand),
    /// Pushes elements onto the head of a list.
    LPush(LPushCommand),
    /// Pushes elements onto the tail of a list.
    RPush(RPushCommand),
    /// Removes and retrieves an element from the head of a list.
    LPop(LPopCommand),
    /// Removes and retrieves an element from the tail of a list.
    RPop(RPopCommand),
    /// Returns the length of a list.
    LLen(LLenCommand),
    /// Retrieves a range of list elements.
    LRange(LRangeCommand),
    /// Authenticates a client.
    Auth(AuthCommand),
    /// Adds geospatial members.
    GeoAdd(GeoAddCommand),
    /// Calculates the distance between geospatial members.
    GeoDist(GetDistCommand),
    /// Retrieves geospatial coordinates.
    GeoPos(GeoPosCommand),
    /// Retrieves members within a geographic radius.
    GeoRadius(GeoRadiusCommand),
    /// Retrieves members within a radius of a reference member.
    GeoRadiusByMember(GeoRadiusByMemberCommand),
    /// Sets a bit at a specified offset.
    SetBit(SetBitCommand),
    /// Retrieves a bit at a specified offset.
    GetBit(GetBitCommand),
    /// Counts set bits in a string.
    BitCount(BitCountCommand),
    /// Performs a bitwise operation on strings.
    BitOp(BitOpCommand),
    /// Finds the position of a bit value.
    BitPos(BitPosCommand),
    /// Subscribes to channels.
    Subscribe(SubscribeCommand),
    /// Unsubscribes from channels.
    Unsubscribe(UnsubscribeCommand),
    /// Publishes a message to a channel.
    Publish(PublishCommand),
    /// Subscribes to channel patterns.
    PSubscribe(PSubscribeCommand),
    /// Unsubscribes from channel patterns.
    PUnsubscribe(PUnsubscribeCommand),
    /// Executes Pub/Sub introspection commands.
    PubSub(PubSubCommand),
    /// Checks server responsiveness.
    Ping(PingCommand),
    /// Returns the supplied message.
    Echo(EchoCommand),
    /// Returns the number of keys in the selected database.
    DbSize(DbSizeCommand),
    /// Returns server information.
    Info(InfoCommand),
    /// Inspects and resets the slow query log.
    SlowLog(SlowLogCommand),
    /// Returns the server time.
    Time(TimeCommand),
    /// Selects a database.
    Select(SelectCommand),
    /// Performs a synchronous database save.
    Save(SaveCommand),
    /// Requests a background database save.
    BgSave(BgSaveCommand),
    /// Requests server shutdown.
    Shutdown(ShutdownCommand),
    /// Adds an entry to a stream.
    XAdd(XAddCommand),
    /// Reads entries from streams.
    XRead(XReadCommand),
    /// Retrieves stream entries in ascending ID order.
    XRange(XRangeCommand),
    /// Retrieves stream entries in descending ID order.
    XRevRange(XRevRangeCommand),
    /// Returns the number of entries in a stream.
    XLen(XLenCommand),
    /// Deletes stream entries.
    XDel(XDelCommand),
    /// Trims a stream to a specified length.
    XTrim(XTrimCommand),
    /// Creates a consumer group for a stream.
    XGroupCreate(XGroupCreateCommand),
    /// Acknowledges stream entries processed by a consumer group.
    XAck(XAckCommand),
    /// Creates a time series.
    TsCreate(TsCreateCommand),
    /// Adds a sample to a time series.
    TsAdd(TsAddCommand),
    /// Retrieves the latest sample from a time series.
    TsGet(TsGetCommand),
    /// Retrieves time-series samples within a range.
    TsRange(TsRangeCommand),
    /// Deletes time-series samples within a range.
    TsDel(TsDelCommand),
}

impl Command {
    #[allow(clippy::too_many_lines)]
    /// Returns the protocol name associated with this command variant.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            Command::Set(_) => "SET",
            Command::Get(_) => "GET",
            Command::Del(_) => "DEL",
            Command::Exists(_) => "EXISTS",
            Command::SetNx(_) => "SETNX",
            Command::MSet(_) => "MSET",
            Command::MGet(_) => "MGET",
            Command::Rename(_) => "RENAME",
            Command::Renamenx(_) => "RENAMENX",
            Command::Flushdb(_) => "FLUSHDB",
            Command::Strlen(_) => "STRLEN",
            Command::Append(_) => "APPEND",
            Command::GetRange(_) => "GETRANGE",
            Command::Incr(_) => "INCR",
            Command::Incrby(_) => "INCRBY",
            Command::Decr(_) => "DECR",
            Command::Decrby(_) => "DECRBY",
            Command::Incrbyfloat(_) => "INCRBYFLOAT",
            Command::Decrbyfloat(_) => "DECRBYFLOAT",
            Command::Setfloat(_) => "SETFLOAT",
            Command::HSet(_) => "HSET",
            Command::HGet(_) => "HGET",
            Command::HmGet(_) => "HMGET",
            Command::HDel(_) => "HDEL",
            Command::HExists(_) => "HEXISTS",
            Command::HLen(_) => "HLEN",
            Command::HKeys(_) => "HKEYS",
            Command::HVals(_) => "HVALS",
            Command::HGetall(_) => "HGETALL",
            Command::HRandField(_) => "HRANDFIELD",
            Command::HIncrBy(_) => "HINCRBY",
            Command::HIncrByFloat(_) => "HINCRBYFLOAT",
            Command::HPfAdd(_) => "PFADD",
            Command::HPfCount(_) => "PFCOUNT",
            Command::HPfMerge(_) => "PFMERGE",
            Command::SAdd(_) => "SADD",
            Command::SRem(_) => "SREM",
            Command::SCard(_) => "SCARD",
            Command::SMembers(_) => "SMEMBERS",
            Command::SIsmember(_) => "SISMEMBER",
            Command::SRandMember(_) => "SRANDMEMBER",
            Command::SPop(_) => "SPOP",
            Command::SInter(_) => "SINTER",
            Command::SUnion(_) => "SUNION",
            Command::SDiff(_) => "SDIFF",
            Command::ZAdd(_) => "ZADD",
            Command::ZRem(_) => "ZREM",
            Command::ZRange(_) => "ZRANGE",
            Command::ZScore(_) => "ZSCORE",
            Command::ZCard(_) => "ZCARD",
            Command::ZRevrange(_) => "ZREVRANGE",
            Command::ZRank(_) => "ZRANK",
            Command::ZRevRank(_) => "ZREVRANK",
            Command::ZCount(_) => "ZCOUNT",
            Command::ZIncrBy(_) => "ZINCRBY",
            Command::LSet(_) => "LSET",
            Command::LRem(_) => "LREM",
            Command::LPush(_) => "LPUSH",
            Command::RPush(_) => "RPUSH",
            Command::LPop(_) => "LPOP",
            Command::RPop(_) => "RPOP",
            Command::LLen(_) => "LLEN",
            Command::LRange(_) => "LRANGE",
            Command::Auth(_) => "AUTH",
            Command::GeoAdd(_) => "GEOADD",
            Command::GeoDist(_) => "GEODIST",
            Command::GeoPos(_) => "GEOPOS",
            Command::GeoRadius(_) => "GEORADIUS",
            Command::GeoRadiusByMember(_) => "GEORADIUSBYMEMBER",
            Command::SetBit(_) => "SETBIT",
            Command::GetBit(_) => "GETBIT",
            Command::BitCount(_) => "BITCOUNT",
            Command::BitOp(_) => "BITOP",
            Command::BitPos(_) => "BITPOS",
            Command::Subscribe(_) => "SUBSCRIBE",
            Command::Unsubscribe(_) => "UNSUBSCRIBE",
            Command::Publish(_) => "PUBLISH",
            Command::PSubscribe(_) => "PSUBSCRIBE",
            Command::PUnsubscribe(_) => "PUNSUBSCRIBE",
            Command::PubSub(_) => "PUBSUB",
            Command::Ping(_) => "PING",
            Command::Echo(_) => "ECHO",
            Command::DbSize(_) => "DBSIZE",
            Command::Info(_) => "INFO",
            Command::SlowLog(_) => "SLOWLOG",
            Command::Time(_) => "TIME",
            Command::Select(_) => "SELECT",
            Command::Save(_) => "SAVE",
            Command::BgSave(_) => "BGSAVE",
            Command::Shutdown(_) => "SHUTDOWN",
            Command::XAdd(_) => "XADD",
            Command::XRead(_) => "XREAD",
            Command::XRange(_) => "XRANGE",
            Command::XRevRange(_) => "XREVRANGE",
            Command::XLen(_) => "XLEN",
            Command::XDel(_) => "XDEL",
            Command::XTrim(_) => "XTRIM",
            Command::XGroupCreate(_) => "XGROUP CREATE",
            Command::XAck(_) => "XACK",
            Command::TsCreate(_) => "TS.CREATE",
            Command::TsAdd(_) => "TS.ADD",
            Command::TsGet(_) => "TS.GET",
            Command::TsRange(_) => "TS.RANGE",
            Command::TsDel(_) => "TS.DEL",
        }
    }

    #[allow(clippy::too_many_lines)]
    #[allow(clippy::redundant_closure_for_method_calls)]
    #[allow(clippy::match_same_arms)]
    /// Returns the primary key associated with this command, if any.
    #[must_use]
    pub fn key(&self) -> Option<&[u8]> {
        match self {
            Command::Set(cmd) => Some(cmd.key.as_bytes()),
            Command::Get(cmd) => Some(cmd.key.as_bytes()),
            Command::SetNx(cmd) => Some(cmd.key.as_bytes()),
            Command::MSet(cmd) => cmd.entries.first().map(|(k, _)| k.as_bytes()), /* entries: Vec<(String, Value)> */
            Command::MGet(cmd) => cmd.keys.first().map(|k| k.as_bytes()),
            Command::Strlen(cmd) => Some(cmd.key.as_bytes()),
            Command::Append(cmd) => Some(cmd.key.as_bytes()),
            Command::GetRange(cmd) => Some(cmd.key.as_bytes()),
            Command::Del(cmd) => Some(cmd.key.as_bytes()),
            Command::Exists(cmd) => cmd.keys.first().map(|k| k.as_bytes()),
            Command::Rename(cmd) => Some(cmd.from.as_bytes()),
            Command::Renamenx(cmd) => Some(cmd.from.as_bytes()),
            Command::Flushdb(_) => None,
            Command::Incr(cmd) => Some(cmd.key.as_bytes()),
            Command::Incrby(cmd) => Some(cmd.key.as_bytes()),
            Command::Decr(cmd) => Some(cmd.key.as_bytes()),
            Command::Decrby(cmd) => Some(cmd.key.as_bytes()),
            Command::Incrbyfloat(cmd) => Some(cmd.key.as_bytes()),
            Command::Decrbyfloat(cmd) => Some(cmd.key.as_bytes()),
            Command::Setfloat(cmd) => Some(cmd.key.as_bytes()),
            Command::HSet(cmd) => Some(cmd.key.as_bytes()),
            Command::HGet(cmd) => Some(cmd.key.as_bytes()),
            Command::HmGet(cmd) => Some(cmd.key.as_bytes()),
            Command::HDel(cmd) => Some(cmd.key.as_bytes()),
            Command::HExists(cmd) => Some(cmd.key.as_bytes()),
            Command::HLen(cmd) => Some(cmd.key.as_bytes()),
            Command::HKeys(cmd) => Some(cmd.key.as_bytes()),
            Command::HVals(cmd) => Some(cmd.key.as_bytes()),
            Command::HGetall(cmd) => Some(cmd.key.as_bytes()),
            Command::HRandField(cmd) => Some(cmd.key.as_bytes()),
            Command::HIncrBy(cmd) => Some(cmd.key.as_bytes()),
            Command::HIncrByFloat(cmd) => Some(cmd.key.as_bytes()),
            Command::HPfAdd(cmd) => Some(cmd.key.as_bytes()),
            Command::HPfCount(cmd) => Some(cmd.key.as_bytes()),
            Command::HPfMerge(cmd) => Some(cmd.data.as_bytes()),
            Command::SAdd(cmd) => Some(cmd.key.as_bytes()),
            Command::SRem(cmd) => Some(cmd.key.as_bytes()),
            Command::SCard(cmd) => Some(cmd.key.as_bytes()),
            Command::SMembers(cmd) => Some(cmd.key.as_bytes()),
            Command::SIsmember(cmd) => Some(cmd.key.as_bytes()),
            Command::SRandMember(cmd) => Some(cmd.key.as_bytes()),
            Command::SPop(cmd) => Some(cmd.key.as_bytes()),
            Command::SInter(cmd) => cmd.keys.first().map(|k| k.as_bytes()),
            Command::SUnion(cmd) => cmd.keys.first().map(|k| k.as_bytes()),
            Command::SDiff(cmd) => cmd.keys.first().map(|k| k.as_bytes()),
            Command::ZAdd(cmd) => Some(cmd.key.as_bytes()),
            Command::ZRem(cmd) => Some(cmd.key.as_bytes()),
            Command::ZRange(cmd) => Some(cmd.key.as_bytes()),
            Command::ZScore(cmd) => Some(cmd.key.as_bytes()),
            Command::ZCard(cmd) => Some(cmd.key.as_bytes()),
            Command::ZRevrange(cmd) => Some(cmd.key.as_bytes()),
            Command::ZRank(cmd) => Some(cmd.key.as_bytes()),
            Command::ZRevRank(cmd) => Some(cmd.key.as_bytes()),
            Command::ZCount(cmd) => Some(cmd.key.as_bytes()),
            Command::ZIncrBy(cmd) => Some(cmd.key.as_bytes()),
            Command::LSet(cmd) => Some(cmd.key.as_bytes()),
            Command::LRem(cmd) => Some(cmd.key.as_bytes()),
            Command::LPush(cmd) => Some(cmd.key.as_bytes()),
            Command::RPush(cmd) => Some(cmd.key.as_bytes()),
            Command::LPop(cmd) => Some(cmd.key.as_bytes()),
            Command::RPop(cmd) => Some(cmd.key.as_bytes()),
            Command::LLen(cmd) => Some(cmd.key.as_bytes()),
            Command::LRange(cmd) => Some(cmd.key.as_bytes()),
            Command::Auth(_) => None,
            Command::GeoAdd(cmd) => Some(cmd.key.as_bytes()),
            Command::GeoDist(cmd) => Some(cmd.key.as_bytes()),
            Command::GeoPos(cmd) => Some(cmd.key.as_bytes()),
            Command::GeoRadius(cmd) => Some(cmd.key.as_bytes()),
            Command::GeoRadiusByMember(cmd) => Some(cmd.key.as_bytes()),
            Command::SetBit(cmd) => Some(cmd.key.as_bytes()),
            Command::GetBit(cmd) => Some(cmd.key.as_bytes()),
            Command::BitCount(cmd) => Some(cmd.key.as_bytes()),
            Command::BitOp(cmd) => cmd.keys.first().map(|k| k.as_bytes()),
            Command::BitPos(cmd) => Some(cmd.key.as_bytes()),
            Command::Subscribe(_) => None,
            Command::Unsubscribe(_) => None,
            Command::Publish(_) => None,
            Command::PSubscribe(_) => None,
            Command::PUnsubscribe(_) => None,
            Command::PubSub(_) => None,
            Command::Ping(_) => None,
            Command::Echo(_) => None,
            Command::DbSize(_) => None,
            Command::Info(_) => None,
            Command::SlowLog(_) => None,
            Command::Time(_) => None,
            Command::Select(_) => None,
            Command::Save(_) => None,
            Command::BgSave(_) => None,
            Command::Shutdown(_) => None,
            Command::XAdd(cmd) => Some(cmd.key.as_bytes()),
            Command::XRead(_) => None,
            Command::XRange(cmd) => Some(cmd.key.as_bytes()),
            Command::XRevRange(cmd) => Some(cmd.key.as_bytes()),
            Command::XLen(cmd) => Some(cmd.key.as_bytes()),
            Command::XDel(cmd) => Some(cmd.key.as_bytes()),
            Command::XTrim(cmd) => Some(cmd.key.as_bytes()),
            Command::XGroupCreate(cmd) => Some(cmd.key.as_bytes()),
            Command::XAck(cmd) => Some(cmd.key.as_bytes()),
            Command::TsCreate(cmd) => Some(cmd.key.as_bytes()),
            Command::TsAdd(cmd) => Some(cmd.key.as_bytes()),
            Command::TsGet(cmd) => Some(cmd.key.as_bytes()),
            Command::TsRange(cmd) => Some(cmd.key.as_bytes()),
            Command::TsDel(cmd) => Some(cmd.key.as_bytes()),
        }
    }
}

impl Command {
    #[allow(clippy::too_many_lines)]
    #[allow(clippy::redundant_closure_for_method_calls)]
    #[allow(clippy::match_same_arms)]
    /// Dispatches the command to its concrete implementation without tracking.
    ///
    /// # Errors
    ///
    /// - Returns the error produced by the selected command implementation.
    fn dispatch(
        &self,
        store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        match self {
            Command::Set(cmd) => cmd.execute(store),
            Command::Get(cmd) => cmd.execute(store),
            Command::Del(cmd) => cmd.execute(store),
            Command::Exists(cmd) => cmd.execute(store),
            Command::SetNx(cmd) => cmd.execute(store),
            Command::MSet(cmd) => cmd.execute(store),
            Command::MGet(cmd) => cmd.execute(store),
            Command::Rename(cmd) => cmd.execute(store),
            Command::Renamenx(cmd) => cmd.execute(store),
            Command::Flushdb(cmd) => cmd.execute(store),
            Command::Strlen(cmd) => cmd.execute(store),
            Command::Append(cmd) => cmd.execute(store),
            Command::GetRange(cmd) => cmd.execute(store),
            Command::Incr(cmd) => cmd.execute(store),
            Command::Incrby(cmd) => cmd.execute(store),
            Command::Decr(cmd) => cmd.execute(store),
            Command::Decrby(cmd) => cmd.execute(store),
            Command::Incrbyfloat(cmd) => cmd.execute(store),
            Command::Decrbyfloat(cmd) => cmd.execute(store),
            Command::Setfloat(cmd) => cmd.execute(store),
            Command::HSet(cmd) => cmd.execute(store),
            Command::HGet(cmd) => cmd.execute(store),
            Command::HmGet(cmd) => cmd.execute(store),
            Command::HDel(cmd) => cmd.execute(store),
            Command::HExists(cmd) => cmd.execute(store),
            Command::HLen(cmd) => cmd.execute(store),
            Command::HKeys(cmd) => cmd.execute(store),
            Command::HVals(cmd) => cmd.execute(store),
            Command::HGetall(cmd) => cmd.execute(store),
            Command::HRandField(cmd) => cmd.execute(store),
            Command::HIncrBy(cmd) => cmd.execute(store),
            Command::HIncrByFloat(cmd) => cmd.execute(store),
            Command::HPfAdd(cmd) => cmd.execute(store),
            Command::HPfCount(cmd) => cmd.execute(store),
            Command::HPfMerge(cmd) => cmd.execute(store),
            Command::SAdd(cmd) => cmd.execute(store),
            Command::SRem(cmd) => cmd.execute(store),
            Command::SCard(cmd) => cmd.execute(store),
            Command::SMembers(cmd) => cmd.execute(store),
            Command::SIsmember(cmd) => cmd.execute(store),
            Command::SRandMember(cmd) => cmd.execute(store),
            Command::SPop(cmd) => cmd.execute(store),
            Command::SInter(cmd) => cmd.execute(store),
            Command::SUnion(cmd) => cmd.execute(store),
            Command::SDiff(cmd) => cmd.execute(store),
            Command::ZAdd(cmd) => cmd.execute(store),
            Command::ZRem(cmd) => cmd.execute(store),
            Command::ZRange(cmd) => cmd.execute(store),
            Command::ZScore(cmd) => cmd.execute(store),
            Command::ZCard(cmd) => cmd.execute(store),
            Command::ZRevrange(cmd) => cmd.execute(store),
            Command::ZRank(cmd) => cmd.execute(store),
            Command::ZRevRank(cmd) => cmd.execute(store),
            Command::ZCount(cmd) => cmd.execute(store),
            Command::ZIncrBy(cmd) => cmd.execute(store),
            Command::LSet(cmd) => cmd.execute(store),
            Command::LRem(cmd) => cmd.execute(store),
            Command::LPush(cmd) => cmd.execute(store),
            Command::RPush(cmd) => cmd.execute(store),
            Command::LPop(cmd) => cmd.execute(store),
            Command::RPop(cmd) => cmd.execute(store),
            Command::LLen(cmd) => cmd.execute(store),
            Command::LRange(cmd) => cmd.execute(store),
            Command::Auth(cmd) => cmd.execute(store),
            Command::GeoAdd(cmd) => cmd.execute(store),
            Command::GeoDist(cmd) => cmd.execute(store),
            Command::GeoPos(cmd) => cmd.execute(store),
            Command::GeoRadius(cmd) => cmd.execute(store),
            Command::GeoRadiusByMember(cmd) => cmd.execute(store),
            Command::SetBit(cmd) => cmd.execute(store),
            Command::GetBit(cmd) => cmd.execute(store),
            Command::BitCount(cmd) => cmd.execute(store),
            Command::BitOp(cmd) => cmd.execute(store),
            Command::BitPos(cmd) => cmd.execute(store),
            Command::Subscribe(cmd) => cmd.execute(store),
            Command::Unsubscribe(cmd) => cmd.execute(store),
            Command::Publish(cmd) => cmd.execute(store),
            Command::PSubscribe(cmd) => cmd.execute(store),
            Command::PUnsubscribe(cmd) => cmd.execute(store),
            Command::PubSub(cmd) => cmd.execute(store),
            Command::Ping(cmd) => cmd.execute(store),
            Command::Echo(cmd) => cmd.execute(store),
            Command::DbSize(cmd) => cmd.execute(store),
            Command::Info(cmd) => cmd.execute(store),
            Command::SlowLog(cmd) => cmd.execute(store),
            Command::Time(cmd) => cmd.execute(store),
            Command::Select(cmd) => cmd.execute(store),
            Command::Save(cmd) => cmd.execute(store),
            Command::BgSave(cmd) => cmd.execute(store),
            Command::Shutdown(cmd) => cmd.execute(store),
            Command::XAdd(cmd) => cmd.execute(store),
            Command::XRead(cmd) => cmd.execute(store),
            Command::XRange(cmd) => cmd.execute(store),
            Command::XRevRange(cmd) => cmd.execute(store),
            Command::XLen(cmd) => cmd.execute(store),
            Command::XDel(cmd) => cmd.execute(store),
            Command::XTrim(cmd) => cmd.execute(store),
            Command::XGroupCreate(cmd) => cmd.execute(store),
            Command::XAck(cmd) => cmd.execute(store),
            Command::TsCreate(cmd) => cmd.execute(store),
            Command::TsAdd(cmd) => cmd.execute(store),
            Command::TsGet(cmd) => cmd.execute(store),
            Command::TsRange(cmd) => cmd.execute(store),
            Command::TsDel(cmd) => cmd.execute(store),
        }
    }
}

/// Records the outcome of a command on `tracker`.
fn record_tracker_result(
    tracker: &mut SlowQueryTracker,
    result: &Result<Value, StoreError>,
) {
    match result {
        Ok(_) => {
            tracker.with_field("result", "success");
        }
        Err(err) => {
            tracker.with_field("result", "error");
            tracker.with_field("error", format!("{err:?}"));
        }
    }
}

impl CommandExecute for Command {
    /// Dispatches the command and records its execution in the slow query log.
    ///
    /// # Errors
    ///
    /// - Returns the error produced by the selected command implementation.
    fn execute(
        &self,
        store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        record_command_processed();

        let mut tracker = SlowQueryTracker::new(self.name());

        if let Some(key) = self.key() {
            tracker.with_field("key", String::from_utf8_lossy(key));
        }

        let result = self.dispatch(store);

        record_tracker_result(&mut tracker, &result);
        tracker.finish();

        result
    }

    /// Returns the command name.
    fn command_name(&self) -> &'static str {
        self.name()
    }

    /// Returns the primary command key, if available.
    fn command_key(&self) -> Option<&[u8]> {
        self.key()
    }
}

impl CommandExecutor {
    /// Creates an executor without client or slot metadata.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            client_addr: None,
            slot_id: None,
        }
    }

    /// Associates a client address with subsequent command executions.
    #[must_use]
    pub fn with_client_addr(
        mut self,
        addr: String,
    ) -> Self {
        self.client_addr = Some(addr);
        self
    }

    /// Associates a cluster slot identifier with subsequent command executions.
    #[must_use]
    pub const fn with_slot_id(
        mut self,
        slot_id: u16,
    ) -> Self {
        self.slot_id = Some(slot_id);
        self
    }

    /// Executes a command and records its execution context and timing.
    ///
    /// # Errors
    ///
    /// - Returns the error produced by the command implementation.
    pub fn execute(
        &self,
        command: &Command,
        store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        record_command_processed();

        let mut tracker = SlowQueryTracker::new(command.name());

        if let Some(ref addr) = self.client_addr {
            tracker.with_field("client_addr", addr);
        }

        if let Some(slot) = self.slot_id {
            tracker.with_field("slot_id", slot);
        }

        if let Some(key) = command.key() {
            tracker.with_field("key", String::from_utf8_lossy(key));
        }

        let result = command.dispatch(store);
        record_tracker_result(&mut tracker, &result);
        tracker.finish();

        result
    }
}

impl Default for CommandExecutor {
    fn default() -> Self {
        Self::new()
    }
}
