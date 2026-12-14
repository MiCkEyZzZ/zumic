//! Parsed commands and command responses.

use crate::Value;

/// Represents a command accepted by the key-value server.
#[derive(Debug, Clone)]
pub enum Command {
    /// Checks whether the server is reachable
    Ping {
        /// Optional message to echo back.
        message: Option<String>,
    },

    /// Returns the supplied string argument
    Echo(String),

    /// Stores a value under the specified key
    Set {
        /// Key to associate with `value`
        key: String,

        /// Value to store
        value: Value,
    },

    /// Retrieves the value associated with the specified key.
    Get {
        /// Key whose value should be retrieved.
        key: String,
    },

    /// Deletes the entry associated with the specified key.
    Del {
        /// Key to delete.
        key: String,
    },

    /// Increments the integer value stored at the specified key.
    Incr {
        /// Key whose value should be incremented.
        key: String,
    },

    /// Increments the integer value stored at the specified key by `value`.
    IncrBy {
        /// Key whose value should be incremented.
        key: String,

        /// Signed increment to apply.
        value: i64,
    },

    /// Decrements the integer value stored at the specified key.
    Decr {
        /// Key whose value should be decremented.
        key: String,
    },

    /// Decrements the integer value stored at the specified key by `value`.
    DecrBy {
        /// Key whose value should be decremented.
        key: String,

        /// Signed decrement amount supplied by the caller.
        value: i64,
    },

    /// Stores multiple key-value pairs as one command.
    MSet {
        /// Entries to store, represented as `(key, value)` pairs.
        entries: Vec<(String, Value)>,
    },

    /// Retrieves the values associated with multiple keys.
    MGet {
        /// Keys to look up, in the requested result order.
        keys: Vec<String>,
    },

    /// Stores a value only if the specified key does not already exist.
    SetNx {
        /// Key to create if it is absent.
        key: String,

        /// Value to store when the key is absent.
        value: Value,
    },

    /// Renames an existing key, replacing the destination if it exists.
    Rename {
        /// Current key name.
        from: String,

        /// New key name.
        to: String,
    },

    /// Renames a key only if the destination key does not already exist.
    RenameNx {
        /// Current key name.
        from: String,

        /// New key name, which must be absent for the operation to succeed.
        to: String,
    },

    /// Authenticates a client using an optional username and a password.
    Auth {
        /// Username to authenticate, or `None` when using password-only auth.
        user: Option<String>,

        /// Password credential.
        pass: String,
    },

    /// Subscribes the client to one or more channels.
    Subscribe {
        /// Channel names to subscribe to.
        channels: Vec<String>,
    },

    /// Removes the client subscription from one or more channels.
    Unsubscribe {
        /// Channel names to unsubscribe from.
        channels: Vec<String>,
    },

    /// Publishes a message to the specified channel.
    Publish {
        /// Destination channel.
        channel: String,

        /// Message payload and its representation.
        message: PubSubMessage,
    },

    /// Returns server information, optionally for a single section.
    Info {
        /// Section to return, or `None` for all sections.
        section: Option<String>,
    },

    /// Inspects or resets the slow query log.
    SlowLog {
        /// Subcommand name: `get`, `len`, or `reset`.
        subcommand: String,

        /// Optional count for `get`.
        count: Option<usize>,
    },
}

/// Represents the payload of a publish/subscribe message.
#[derive(Debug, Clone, PartialEq)]
pub enum PubSubMessage {
    /// n opaque binary payload
    Bytes(Vec<u8>),

    /// A UTF-8 text payload
    String(String),

    /// A JSON payload represented by `serde_json::Value`
    Json(serde_json::Value),

    /// A serialized payload with an associated content type
    Serialized {
        /// Serialized message bytes
        data: Vec<u8>,

        /// Content type describing the serialized representation
        content_type: String,
    },
}

impl Command {
    /// Returns the canonical lowercase name of this command.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            Command::Ping { .. } => "ping",
            Command::Echo(_) => "echo",
            Command::Set { .. } => "set",
            Command::Get { .. } => "get",
            Command::Del { .. } => "del",
            Command::Incr { .. } => "incr",
            Command::IncrBy { .. } => "incrby",
            Command::Decr { .. } => "decr",
            Command::DecrBy { .. } => "decrby",
            Command::MSet { .. } => "mset",
            Command::MGet { .. } => "mget",
            Command::SetNx { .. } => "setnx",
            Command::Rename { .. } => "rename",
            Command::RenameNx { .. } => "renamenx",
            Command::Auth { .. } => "auth",
            // Pub/Sub commands.
            Command::Subscribe { .. } => "subscribe",
            Command::Unsubscribe { .. } => "unsubscribe",
            Command::Publish { .. } => "publish",
            // Introspection commands.
            Command::Info { .. } => "info",
            Command::SlowLog { .. } => "slowlog",
        }
    }
}

/// Represents a response returned by the server after processing a command.
#[derive(Debug, Clone)]
pub enum Response {
    /// Indicates that an operation completed successfully without a value.
    Ok,

    /// Returns a storage value.
    Value(Value),

    /// Reports an error encountered while processing a command.
    Error(String),

    /// Indicates that the requested key or resource was not found.
    NotFound,

    /// Returns a signed integer result.
    Integer(i64),

    /// Returns a floating-point result.
    Float(f64),

    /// Returns a boolean result.
    Bool(bool),

    /// Returns a UTF-8 string result.
    String(String),

    /// Delivers a published message to a subscribed client.
    Message {
        /// Channel on which the message was published.
        channel: String,

        /// Published message payload.
        message: PubSubMessage,
    },

    /// Confirms that the client is subscribed to a channel.
    Subscribed {
        /// Channel that was subscribed to.
        channel: String,

        /// Number of active subscriptions held by the client.
        count: i64,
    },

    /// Confirms that the client has unsubscribed from a channel.
    Unsubscribed {
        /// Channel that was unsubscribed from.
        channel: String,

        /// Number of active subscriptions remaining for the client.
        count: i64,
    },
}
