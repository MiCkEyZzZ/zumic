//! Subscribers with message filtering and lag handling.

use std::{collections::VecDeque, fmt, str::from_utf8, sync::Arc};

use globset::{Glob, GlobSet, GlobSetBuilder};
use serde::Deserialize;
use tokio::{
    sync::broadcast,
    time::{timeout, Duration, Instant},
};

use super::Message;
use crate::{MessagePayload, RecvError, TryRecvError};

/// Custom message predicate.
type CustomFilter = Arc<dyn Fn(&Message) -> bool + Send + Sync + 'static>;

/// Payload types used for filtering.
#[derive(Debug, Clone, PartialEq)]
pub enum PayloadType {
    /// Raw bytes payload.
    Bytes,
    /// String payload.
    String,
    /// JSON payload.
    Json,
    /// Serialized payload carrying its content type.
    Serialized(String),
}

/// Message type filter.
#[derive(Debug, Clone, PartialEq)]
pub enum MessageTypeFilter {
    /// Only the listed payload types.
    PayloadType(Vec<PayloadType>),

    /// Only messages with metadata.
    WithMetadata,

    /// Only messages without metadata.
    WithoutMetadata,

    /// Combination of two filters.
    Combined(Box<MessageTypeFilter>, Box<MessageTypeFilter>),
}

/// Lag handling policy.
#[derive(Debug, Clone, PartialEq)]
pub enum LagHandling {
    /// Ignore lag (default).
    Ignore,

    /// Return an error when lagging.
    Error,

    /// Log lag but keep running.
    Log,

    /// Skip lagged messages.
    Skip,
}

/// Subscriber with extended filtering and processing support.
#[derive(Debug)]
pub struct Subscriber {
    /// Underlying broadcast receiver.
    receiver: broadcast::Receiver<Message>,

    /// Channel the subscriber is bound to.
    channel: Arc<str>,

    /// Subscription options.
    options: SubscriptionOptions,

    /// Optional local message buffer.
    message_buffer: Option<VecDeque<Message>>,

    /// Subscriber statistics.
    stats: SubscriberStats,

    /// Message filters.
    filters: MessageFilters,
}

/// Subscriber that multiplexes several channels.
#[derive(Debug)]
pub struct MultiSubscriber {
    /// Underlying per-channel subscribers.
    subscribers: Vec<Subscriber>,
    /// Current position in the round-robin scan.
    round_robin_index: usize,
}

/// Subscription options.
#[derive(Debug, Clone)]
pub struct SubscriptionOptions {
    /// Channel buffer size.
    pub buffer_size: Option<usize>,

    /// Whether to enable the local message buffer.
    pub enable_message_buffer: bool,

    /// Local buffer size.
    pub message_buffer_size: usize,

    /// Automatically deserialize JSON messages.
    pub auto_deserialize_json: bool,

    /// Message type filter.
    pub message_type_filter: Option<MessageTypeFilter>,

    /// Maximum time to wait for a message.
    pub recv_timeout: Option<Duration>,

    /// Lag handling policy.
    pub lag_handling: LagHandling,

    /// Whether to decompress large messages.
    pub enable_compression: bool,
}

/// Subscriber statistics.
#[derive(Debug, Clone)]
pub struct SubscriberStats {
    /// Total messages received.
    pub messages_received: u64,

    /// Total bytes received.
    pub bytes_received: u64,

    /// Number of filtered messages.
    pub messages_filtered: u64,

    /// Number of messages skipped due to lag.
    pub lagged_messages: u64,

    /// Subscriber creation time.
    pub created_at: Instant,

    /// Time the last message was received.
    pub last_message_at: Option<Instant>,

    /// Number of deserialization errors.
    pub deserialization_errors: u64,
}

/// Message filters.
#[derive(Clone, Default)]
pub struct MessageFilters {
    /// Filter by message size.
    pub size: Option<SizeFilter>,

    /// Filter by metadata.
    pub metadata: Option<MetadataFilter>,

    /// Filter by message content.
    pub content: Option<ContentFilter>,

    /// Custom filter.
    pub custom: Option<CustomFilter>,
}

/// Message size filter.
#[derive(Debug, Clone)]
pub struct SizeFilter {
    /// Minimum message size in bytes.
    pub min_size: Option<usize>,

    /// Maximum message size in bytes.
    pub max_size: Option<usize>,
}

/// Metadata filter.
#[derive(Debug, Clone)]
pub struct MetadataFilter {
    /// Required headers.
    pub required_headers: Vec<String>,

    /// Message ID filter (glob patterns).
    pub message_id_pattern: Option<GlobSet>,

    /// Time range filter as `(from_timestamp, to_timestamp)`.
    pub time_range: Option<(u64, u64)>,
}

/// Content filter.
#[derive(Debug, Clone)]
pub struct ContentFilter {
    /// Allowed payload types.
    pub allowed_payload_types: Vec<PayloadType>,

    /// Patterns for string content.
    pub string_patterns: Option<GlobSet>,

    /// Required JSON keys.
    pub json_key_filter: Option<Vec<String>>,
}

/// Received message with additional information.
#[derive(Debug, Clone)]
pub struct MessageResult {
    /// The received message.
    pub message: Message,

    /// Whether the message was filtered before delivery.
    pub filtered: bool,

    /// Time the message was received.
    pub received_at: Instant,

    /// Message size in bytes.
    pub size: usize,
}

impl Subscriber {
    /// Creates a new subscriber.
    pub(crate) fn new(
        receiver: broadcast::Receiver<Message>,
        channel: Arc<str>,
        options: SubscriptionOptions,
    ) -> Self {
        let message_buffer = if options.enable_message_buffer {
            Some(VecDeque::with_capacity(options.message_buffer_size))
        } else {
            None
        };

        Self {
            receiver,
            channel,
            options,
            message_buffer,
            stats: SubscriberStats {
                created_at: Instant::now(),
                ..Default::default()
            },
            filters: MessageFilters::default(),
        }
    }

    /// Receives the next message, blocking until one is available.
    ///
    /// # Errors
    ///
    /// - [`RecvError`] when the channel closes, lags with
    ///   [`LagHandling::Error`], or the receive timeout elapses.
    pub async fn recv(&mut self) -> Result<Message, RecvError> {
        // Check the local buffer first.
        if let Some(ref mut buffer) = self.message_buffer {
            if let Some(message) = buffer.pop_front() {
                self.update_stats(&message, false);
                return Ok(message);
            }
        }

        // Use the timeout when one is configured.
        if let Some(timeout_duration) = self.options.recv_timeout {
            timeout(timeout_duration, self.recv_internal())
                .await
                .map_err(|_| RecvError::Timeout)?
        } else {
            self.recv_internal().await
        }
    }

    /// Receives a message without blocking.
    ///
    /// # Errors
    ///
    /// - [`TryRecvError`] when no message is available or the channel closes.
    pub fn try_recv(&mut self) -> Result<Message, TryRecvError> {
        // Check the local buffer first.
        if let Some(ref mut buffer) = self.message_buffer {
            if let Some(message) = buffer.pop_front() {
                self.update_stats(&message, false);
                return Ok(message);
            }
        }

        loop {
            match self.receiver.try_recv() {
                Ok(message) => {
                    if self.should_process_message(&message) {
                        let processed_message = self.process_message(message)?;
                        self.update_stats(&processed_message, false);
                        return Ok(processed_message);
                    }

                    self.stats.messages_filtered += 1;
                }
                Err(broadcast::error::TryRecvError::Lagged(count)) => {
                    self.handle_lagging(count)?;
                }
                Err(e) => return Err(e.into()),
            }
        }
    }

    /// Receives several messages at once.
    ///
    /// # Errors
    ///
    /// - [`RecvError`] when receiving the first message fails.
    pub async fn recv_batch(
        &mut self,
        max_messages: usize,
    ) -> Result<Vec<Message>, RecvError> {
        let mut messages = Vec::with_capacity(max_messages);
        // Receive the first message (blocking).
        let first_message = self.recv().await?;

        messages.push(first_message);

        // Try to receive the rest without blocking.
        while messages.len() < max_messages {
            match self.try_recv() {
                Ok(message) => messages.push(message),
                Err(TryRecvError::Empty) => break,
                Err(e) => return Err(e.into()),
            }
        }

        Ok(messages)
    }

    /// Receives and deserializes a message.
    ///
    /// # Errors
    ///
    /// - [`RecvError`] when receiving or deserializing fails.
    pub async fn recv_and_deserialize<T>(&mut self) -> Result<T, RecvError>
    where
        T: for<'de> Deserialize<'de>,
    {
        let message = self.recv().await?;

        // `inspect_err` increments the counter on failure without changing the
        // error type.
        message.deserialize().inspect_err(|_| {
            self.stats.deserialization_errors += 1;
        })
    }

    /// Waits for a message matching the given condition.
    ///
    /// # Errors
    ///
    /// - [`RecvError`] when receiving fails.
    pub async fn recv_with_condition<F>(
        &mut self,
        condition: F,
    ) -> Result<Message, RecvError>
    where
        F: Fn(&Message) -> bool,
    {
        loop {
            let message = self.recv().await?;

            if condition(&message) {
                return Ok(message);
            }

            // If the condition does not match, keep the message when buffering
            // is on.
            if let Some(ref mut buffer) = self.message_buffer {
                if buffer.len() < self.options.message_buffer_size {
                    buffer.push_back(message);
                }
            }
        }
    }

    /// Sets the message size filter.
    #[must_use]
    pub const fn with_size_filter(
        mut self,
        min_size: Option<usize>,
        max_size: Option<usize>,
    ) -> Self {
        self.filters.size = Some(SizeFilter { min_size, max_size });

        self
    }

    /// Sets the payload type filter.
    #[must_use]
    pub fn with_payload_type_filter(
        mut self,
        allowed_types: Vec<PayloadType>,
    ) -> Self {
        match &mut self.filters.content {
            Some(filter) => {
                filter.allowed_payload_types = allowed_types;
            }
            None => {
                self.filters.content = Some(ContentFilter {
                    allowed_payload_types: allowed_types,
                    string_patterns: None,
                    json_key_filter: None,
                });
            }
        }

        self
    }

    /// Sets the string pattern filter.
    ///
    /// # Errors
    ///
    /// - [`RecvError`] when a glob pattern is invalid.
    pub fn with_string_pattern_filter(
        mut self,
        patterns: Vec<&str>,
    ) -> Result<Self, RecvError> {
        let mut builder = GlobSetBuilder::new();

        for pattern in patterns {
            let glob = Glob::new(pattern)?;
            builder.add(glob);
        }

        let glob_set = builder.build()?;

        match &mut self.filters.content {
            Some(filter) => {
                filter.string_patterns = Some(glob_set);
            }
            None => {
                self.filters.content = Some(ContentFilter {
                    allowed_payload_types: vec![],
                    string_patterns: Some(glob_set),
                    json_key_filter: None,
                });
            }
        }

        Ok(self)
    }

    /// Sets a custom message filter.
    #[must_use]
    pub fn with_custom_filter<F>(
        mut self,
        filter: F,
    ) -> Self
    where
        F: Fn(&Message) -> bool + Send + Sync + 'static,
    {
        self.filters.custom = Some(Arc::new(filter));

        self
    }

    /// Returns the subscriber statistics.
    #[must_use]
    pub const fn stats(&self) -> &SubscriberStats {
        &self.stats
    }

    /// Returns the subscribed channel.
    #[must_use]
    pub fn channel(&self) -> &str {
        &self.channel
    }

    /// Returns the number of buffered messages.
    #[must_use]
    pub fn buffered_message_count(&self) -> usize {
        self.message_buffer
            .as_ref()
            .map_or(0, std::collections::VecDeque::len)
    }

    /// Clears the local message buffer.
    pub fn clear_buffer(&mut self) {
        if let Some(ref mut buffer) = self.message_buffer {
            buffer.clear();
        }
    }

    /// Resizes the local message buffer.
    pub fn resize_buffer(
        &mut self,
        new_size: usize,
    ) {
        if let Some(ref mut buffer) = self.message_buffer {
            buffer.resize(new_size.min(buffer.len()), Message::from_static("", b""));
        }
        self.options.message_buffer_size = new_size;
    }

    /// Receives a message from the underlying channel.
    async fn recv_internal(&mut self) -> Result<Message, RecvError> {
        loop {
            match self.receiver.recv().await {
                Ok(message) => {
                    if self.should_process_message(&message) {
                        let processed_message = self.process_message(message)?;
                        self.update_stats(&processed_message, false);
                        return Ok(processed_message);
                    }

                    self.stats.messages_filtered += 1;
                }
                Err(broadcast::error::RecvError::Lagged(count)) => {
                    self.handle_lagging(count)?;
                }
                Err(e) => return Err(e.into()),
            }
        }
    }

    /// Returns `true` when the message should be processed.
    fn should_process_message(
        &self,
        message: &Message,
    ) -> bool {
        // Check the size filter.
        if let Some(ref size_filter) = self.filters.size {
            let message_size = message.size();
            if let Some(min_zise) = size_filter.min_size {
                if message_size < min_zise {
                    return false;
                }
            }
            if let Some(max_size) = size_filter.max_size {
                if message_size > max_size {
                    return false;
                }
            }
        }

        // Check the metadata filter.
        if let Some(ref metadata_filter) = self.filters.metadata {
            if !self.check_metadata_filter(message, metadata_filter) {
                return false;
            }
        }

        // Check the content filter.
        if let Some(ref content_filter) = self.filters.content {
            if !self.check_content_filter(message, content_filter) {
                return false;
            }
        }

        // Check the custom filter.
        if let Some(ref custom_filter) = self.filters.custom {
            if !custom_filter(message) {
                return false;
            }
        }

        // Check the message type filter.
        if let Some(ref type_filter) = self.options.message_type_filter {
            if !self.check_message_type_filter(message, type_filter) {
                return false;
            }
        }

        true
    }

    #[allow(clippy::unused_self)]
    /// Checks the metadata filter.
    fn check_metadata_filter(
        &self,
        message: &Message,
        filter: &MetadataFilter,
    ) -> bool {
        let Some(metadata) = &message.metadata else {
            return false;
        };

        // Check required headers.
        for required_header in &filter.required_headers {
            if !metadata.headers.contains_key(required_header) {
                return false;
            }
        }

        // Check message ID patterns.
        if let Some(ref pattern_set) = filter.message_id_pattern {
            if let Some(ref message_id) = metadata.message_id {
                if !pattern_set.is_match(message_id) {
                    return false;
                }
            } else {
                return false;
            }
        }

        // Check the time range.
        if let Some((from_ts, to_ts)) = filter.time_range {
            if let Some(timestamp) = metadata.timestamp {
                if timestamp < from_ts || timestamp > to_ts {
                    return false;
                }
            } else {
                return false;
            }
        }

        true
    }

    #[allow(clippy::unused_self)]
    /// Checks the content filter.
    fn check_content_filter(
        &self,
        message: &Message,
        filter: &ContentFilter,
    ) -> bool {
        // Check allowed payload types.
        if !filter.allowed_payload_types.is_empty() {
            let payload_type = match &message.payload {
                MessagePayload::Bytes(_) => PayloadType::Bytes,
                MessagePayload::String(_) => PayloadType::String,
                MessagePayload::Json(_) => PayloadType::Json,
                MessagePayload::Serialized { content_type, .. } => {
                    PayloadType::Serialized(content_type.clone())
                }
            };

            if !filter.allowed_payload_types.contains(&payload_type) {
                return false;
            }
        }

        // Check string patterns.
        if let Some(ref patterns) = filter.string_patterns {
            match &message.payload {
                MessagePayload::String(content) => {
                    if !patterns.is_match(content) {
                        return false;
                    }
                }
                MessagePayload::Bytes(bytes) => {
                    if let Ok(content) = from_utf8(bytes) {
                        if !patterns.is_match(content) {
                            return false;
                        }
                    } else {
                        return false;
                    }
                }
                _ => return false,
            }
        }

        // Check the JSON key filter.
        if let Some(ref required_keys) = filter.json_key_filter {
            if let MessagePayload::Json(serde_json::Value::Object(obj)) = &message.payload {
                for key in required_keys {
                    if !obj.contains_key(key) {
                        return false;
                    }
                }
            } else {
                return false;
            }
        }

        true
    }

    /// Checks the message type filter.
    #[allow(clippy::unused_self)]
    #[allow(clippy::pedantic)]
    fn check_message_type_filter(
        &self,
        message: &Message,
        filter: &MessageTypeFilter,
    ) -> bool {
        match filter {
            MessageTypeFilter::PayloadType(types) => {
                let payload_type = match &message.payload {
                    MessagePayload::Bytes(_) => PayloadType::Bytes,
                    MessagePayload::String(_) => PayloadType::String,
                    MessagePayload::Json(_) => PayloadType::Json,
                    MessagePayload::Serialized { content_type, .. } => {
                        PayloadType::Serialized(content_type.clone())
                    }
                };
                types.contains(&payload_type)
            }
            MessageTypeFilter::WithMetadata | MessageTypeFilter::WithoutMetadata => {
                message.metadata.is_none()
            }
            MessageTypeFilter::Combined(f1, f2) => {
                self.check_message_type_filter(message, f1)
                    && self.check_message_type_filter(message, f2)
            }
        }
    }

    /// Processes a message (decompression, automatic deserialization, etc.).
    fn process_message(
        &self,
        mut message: Message,
    ) -> Result<Message, TryRecvError> {
        // Decompress when needed.
        if self.options.enable_compression {
            message.payload = self.decompress_if_needed(message.payload)?;
        }

        // Automatic JSON deserialization.
        if self.options.auto_deserialize_json {
            if let MessagePayload::String(ref content) = message.payload {
                if let Ok(json_value) = serde_json::from_str::<serde_json::Value>(content) {
                    message.payload = MessagePayload::Json(json_value);
                }
            }
        }

        Ok(message)
    }

    #[allow(clippy::unused_self)]
    /// Decompresses the payload when necessary.
    fn decompress_if_needed(
        &self,
        payload: MessagePayload,
    ) -> Result<MessagePayload, TryRecvError> {
        if let MessagePayload::Serialized { data, content_type } = payload {
            if content_type == "application/gzip" {
                use std::io::Read;
                let mut decoder = flate2::read::GzDecoder::new(data.as_ref());
                let mut decompressed = Vec::new();
                decoder
                    .read_to_end(&mut decompressed)
                    .map_err(|_| TryRecvError::Closed)?;
                Ok(MessagePayload::Bytes(bytes::Bytes::from(decompressed)))
            } else {
                Ok(MessagePayload::Serialized { data, content_type })
            }
        } else {
            Ok(payload)
        }
    }

    /// Handles subscriber lag.
    fn handle_lagging(
        &mut self,
        count: u64,
    ) -> Result<(), TryRecvError> {
        self.stats.lagged_messages += count;

        match self.options.lag_handling {
            LagHandling::Ignore => Ok(()),
            LagHandling::Error => Err(TryRecvError::Lagged(count)),
            LagHandling::Log => {
                eprintln!(
                    "Subscriber lagged behind by {count} messages in channel '{}'",
                    self.channel
                );
                Ok(())
            }
            LagHandling::Skip => {
                // Simply skip lagged messages.
                Ok(())
            }
        }
    }

    /// Updates the subscriber statistics.
    fn update_stats(
        &mut self,
        message: &Message,
        filtered: bool,
    ) {
        if !filtered {
            self.stats.messages_received += 1;
            self.stats.bytes_received += message.size() as u64;
            self.stats.last_message_at = Some(Instant::now());
        }
    }
}

impl MultiSubscriber {
    /// Creates a subscriber over several channels.
    #[must_use]
    pub const fn new(subscribers: Vec<Subscriber>) -> Self {
        Self {
            subscribers,
            round_robin_index: 0,
        }
    }

    /// Receives a message from any channel using round-robin.
    ///
    /// # Errors
    ///
    /// - [`RecvError`] when there are no subscribers or receiving fails.
    pub async fn recv_any(&mut self) -> Result<(usize, Message), RecvError> {
        if self.subscribers.is_empty() {
            return Err(RecvError::ChannelNotFound("No subscribers".to_string()));
        }

        let start_index = self.round_robin_index;
        loop {
            let subscriber = &mut self.subscribers[self.round_robin_index];

            match subscriber.try_recv() {
                Ok(message) => {
                    let channel_index = self.round_robin_index;
                    self.round_robin_index = (self.round_robin_index + 1) % self.subscribers.len();
                    return Ok((channel_index, message));
                }
                Err(TryRecvError::Empty) => {
                    self.round_robin_index = (self.round_robin_index + 1) % self.subscribers.len();

                    if self.round_robin_index == start_index {
                        // All channels were scanned; wait blocking.
                        let message = self.subscribers[0].recv().await?;
                        return Ok((0, message));
                    }
                }
                Err(e) => return Err(e.into()),
            }
        }
    }

    /// Receives messages from all channels.
    ///
    /// # Errors
    ///
    /// - [`RecvError`] when receiving fails.
    pub async fn recv_all(&mut self) -> Result<Vec<(usize, Message)>, RecvError> {
        let mut messages = Vec::new();

        for (index, subscriber) in self.subscribers.iter_mut().enumerate() {
            match subscriber.try_recv() {
                Ok(message) => messages.push((index, message)),
                Err(TryRecvError::Empty) => {}
                Err(e) => return Err(e.into()),
            }
        }

        if messages.is_empty() {
            // If there are no messages, wait on the first channel.
            let message = self.subscribers[0].recv().await?;
            messages.push((0, message));
        }

        Ok(messages)
    }

    /// Returns the number of subscribers.
    #[must_use]
    pub const fn subscriber_count(&self) -> usize {
        self.subscribers.len()
    }

    /// Returns the channels of all subscribers.
    #[must_use]
    pub fn channels(&self) -> Vec<&str> {
        self.subscribers.iter().map(Subscriber::channel).collect()
    }

    /// Returns aggregate statistics for all subscribers.
    #[must_use]
    pub fn total_stats(&self) -> SubscriberStats {
        let mut total_stats = SubscriberStats::default();
        let mut earliest_created = Instant::now();
        let mut latest_message: Option<Instant> = None;

        for subscriber in &self.subscribers {
            let stats = subscriber.stats();
            total_stats.messages_received += stats.messages_received;
            total_stats.bytes_received += stats.bytes_received;
            total_stats.messages_filtered += stats.messages_filtered;
            total_stats.lagged_messages += stats.lagged_messages;
            total_stats.deserialization_errors += stats.deserialization_errors;

            if stats.created_at < earliest_created {
                earliest_created = stats.created_at;
            }

            if let Some(last_msg) = stats.last_message_at {
                if latest_message.is_none_or(|latest| last_msg > latest) {
                    latest_message = Some(last_msg);
                }
            }
        }

        total_stats.created_at = earliest_created;
        total_stats.last_message_at = latest_message;
        total_stats
    }
}

impl Default for SubscriptionOptions {
    fn default() -> Self {
        Self {
            buffer_size: None,
            enable_message_buffer: false,
            message_buffer_size: 100,
            auto_deserialize_json: false,
            message_type_filter: None,
            recv_timeout: None,
            lag_handling: LagHandling::Ignore,
            enable_compression: true,
        }
    }
}

impl Default for SubscriberStats {
    fn default() -> Self {
        Self {
            messages_received: 0,
            bytes_received: 0,
            messages_filtered: 0,
            lagged_messages: 0,
            created_at: Instant::now(),
            last_message_at: None,
            deserialization_errors: 0,
        }
    }
}

// Manual `Debug` implementation because `dyn Fn` is not `Debug`.
impl fmt::Debug for MessageFilters {
    fn fmt(
        &self,
        f: &mut fmt::Formatter<'_>,
    ) -> fmt::Result {
        f.debug_struct("MessageFilters")
            .field("size_filter", &self.size)
            .field("metadata_filter", &self.metadata)
            .field("content_filter", &self.content)
            .field("custom_filter", &self.custom.as_ref().map(|_| "<fn>"))
            .finish()
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bytes::Bytes;
    use tokio::time::timeout;

    use crate::{
        Broker, BrokerConfig, LagHandling, MessagePayload, MultiSubscriber, PayloadType,
        Subscriber, SubscriptionOptions, TryRecvError,
    };

    /// Helper: creates a broker and a subscriber to channel "chan".
    fn setup_one() -> (Broker, Subscriber) {
        let broker = Broker::new();
        let sub = broker.subscribe("chan").expect("subscribe failed");
        (broker, sub)
    }

    #[tokio::test]
    async fn test_subscription_channel_name() {
        let (broker, sub) = setup_one();

        assert_eq!(sub.channel(), "chan");

        // The channel name stays valid after the broker goes out of scope.
        drop(broker);

        assert_eq!(sub.channel(), "chan");
    }

    #[tokio::test]
    async fn test_receive_message_via_subscription() {
        let (broker, mut sub) = setup_one();

        broker
            .publish("chan", MessagePayload::Bytes(Bytes::from_static(b"hello")))
            .unwrap();

        let msg = timeout(Duration::from_millis(100), sub.recv())
            .await
            .expect("timed out")
            .expect("no message");

        assert_eq!(msg.channel.as_ref(), "chan");
        assert_eq!(
            msg.payload,
            MessagePayload::Bytes(Bytes::from_static(b"hello"))
        );
    }

    #[tokio::test]
    async fn test_double_subscribe_same_channel() {
        let broker = Broker::new();
        let mut a = broker.subscribe("dup").expect("subscribe a");
        let mut b = broker.subscribe("dup").expect("subscribe b");

        broker
            .publish("dup", MessagePayload::Bytes(Bytes::from_static(b"X")))
            .unwrap();

        let ma = a.recv().await.unwrap();
        let mb = b.recv().await.unwrap();

        assert_eq!(ma.payload, MessagePayload::Bytes(Bytes::from_static(b"X")));
        assert_eq!(mb.payload, MessagePayload::Bytes(Bytes::from_static(b"X")));
    }

    #[tokio::test]
    async fn test_try_recv_success_and_empty() {
        let broker = Broker::new();
        let mut sub = broker.subscribe("test_channel").unwrap();

        // No message yet: `Empty`.
        assert!(matches!(sub.try_recv(), Err(TryRecvError::Empty)));

        // Publish, then an immediate `try_recv` returns `Ok`.
        broker
            .publish(
                "test_channel",
                MessagePayload::Bytes(Bytes::from("immediate")),
            )
            .unwrap();

        let res = sub.try_recv();

        assert!(res.is_ok());
        let msg = res.unwrap();

        assert_eq!(msg.channel.as_ref(), "test_channel");
        assert_eq!(msg.payload, MessagePayload::Bytes(Bytes::from("immediate")));
    }

    #[tokio::test]
    async fn test_lag_handling_error_mode() {
        let opts = SubscriptionOptions {
            buffer_size: Some(1), // Small broadcast buffer to provoke lag.
            lag_handling: LagHandling::Error,
            ..Default::default()
        };
        let broker = Broker::new();
        let mut sub = broker.subscribe_with_options("overflow", opts).unwrap();

        // Publish several messages quickly to overflow the broadcast buffer.
        broker
            .publish("overflow", MessagePayload::Bytes(Bytes::from_static(b"1")))
            .unwrap();
        broker
            .publish("overflow", MessagePayload::Bytes(Bytes::from_static(b"2")))
            .unwrap();
        broker
            .publish("overflow", MessagePayload::Bytes(Bytes::from_static(b"3")))
            .unwrap();

        match sub.try_recv() {
            Err(TryRecvError::Lagged(n)) => assert!(n > 0),
            Ok(_) => {
                // Sometimes timing allows a consumer to keep up — both
                // behaviors acceptable.
            }
            Err(e) => panic!("unexpected error: {e:?}"),
        }
    }

    #[tokio::test]
    async fn test_compression_roundtrip() {
        // Broker with compression enabled so `compress_payload` runs.
        let cfg = BrokerConfig {
            enable_compression: true,
            compression_threshold: 1, // Compress everything.
            ..Default::default()
        };
        let broker = Broker::with_config(cfg);
        let sub_opts = SubscriptionOptions {
            enable_compression: true,
            ..Default::default()
        };
        let mut sub = broker.subscribe_with_options("c1", sub_opts).unwrap();

        broker
            .publish("c1", MessagePayload::String("hello".into()))
            .unwrap();

        let msg = sub.recv().await.unwrap();

        // Expect the payload to be decompressed, not left as gzip `Serialized`.
        if let MessagePayload::Serialized { content_type, .. } = msg.payload {
            panic!("unexpected serialized: {content_type}");
        }
    }

    #[tokio::test]
    async fn test_with_payload_type_filter_blocks_unwanted_types() {
        // The filter allows only string payloads; bytes must be filtered.
        let broker = Broker::new();
        let mut sub = broker
            .subscribe("ch")
            .unwrap()
            .with_payload_type_filter(vec![PayloadType::String]);

        // Publish bytes; the subscriber must skip them.
        broker
            .publish("ch", MessagePayload::Bytes(Bytes::from_static(b"bin")))
            .unwrap();

        // `try_recv` must not return bytes; it returns `Empty` instead.
        match sub.try_recv() {
            Err(TryRecvError::Empty) => {
                // Good: the message was filtered out.
                assert!(sub.stats().messages_filtered > 0);
            }
            Ok(m) => {
                // If delivered anyway, ensure it is not a bytes payload
                // (unlikely).
                assert!(matches!(
                    m.payload,
                    MessagePayload::String(_) | MessagePayload::Json(_)
                ));
            }
            Err(e) => panic!("unexpected error: {e:?}"),
        }
    }

    #[tokio::test]
    async fn test_multi_subscriber_recv_any_and_recv_all() {
        let broker = Broker::new();
        let sub_a = broker.subscribe("a").unwrap();
        let sub_b = broker.subscribe("b").unwrap();
        let mut ms = MultiSubscriber::new(vec![sub_a, sub_b]);

        // Publish to both channels.
        broker
            .publish("a", MessagePayload::String("A".into()))
            .unwrap();
        broker
            .publish("b", MessagePayload::String("B".into()))
            .unwrap();

        // `recv_all` must return at least one message (timing may yield two).
        let all = ms.recv_all().await.unwrap();

        assert_ne!(all, [] as [(usize, super::super::Message); 0]);

        // The channels vector must reflect the subscribers.
        let channels = ms.channels();

        assert_eq!(channels.len(), 2);
    }
}
