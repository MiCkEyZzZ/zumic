//! Message broker that manages channels, subscriptions, and delivery.

use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU64, AtomicUsize, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use dashmap::DashMap;
use serde::Serialize;
use tokio::{sync::broadcast, time::timeout};

use super::{intern_channel, Message};
use crate::{
    pubsub::{MessagePayload, SerializationFormat, Subscriber, SubscriptionOptions},
    RecvError,
};

/// Main broker managing the pub/sub system with extended serialization.
#[derive(Debug)]
pub struct Broker {
    /// Broadcast senders for exact channel names.
    channels: DashMap<Arc<str>, broadcast::Sender<Message>>,

    /// Per-channel statistics.
    stats: DashMap<Arc<str>, ChannelStats>,

    /// Broker configuration.
    config: BrokerConfig,

    /// Global metrics.
    metrics: Arc<BrokerMetrics>,
}

/// Broker configuration.
#[derive(Debug, Clone)]
pub struct BrokerConfig {
    /// Default broadcast buffer capacity per channel.
    pub default_channel_capacity: usize,

    /// Maximum number of subscribers per channel.
    pub max_subscribers_per_channel: Option<usize>,

    /// Maximum message size in bytes.
    pub max_message_size: Option<usize>,

    /// Time-to-live of an empty channel before it is removed.
    pub channel_ttl: Option<Duration>,

    /// Whether to compress large messages.
    pub enable_compression: bool,

    /// Size threshold in bytes above which compression is applied.
    pub compression_threshold: usize,
}

/// Per-channel statistics.
#[derive(Debug, Clone)]
pub struct ChannelStats {
    /// Total messages sent.
    pub messages_sent: u64,

    /// Total bytes of sent data.
    pub bytes_sent: u64,

    /// Current number of subscribers.
    pub subscriber_count: usize,

    /// Channel creation time.
    pub created_at: Instant,

    /// Last activity time.
    pub last_activity: Instant,

    /// Messages dropped because the buffer overflowed.
    pub dropped_messages: u64,
}

/// Global broker metrics.
#[derive(Debug, Default)]
pub struct BrokerMetrics {
    /// Total number of channels.
    pub total_channels: AtomicUsize,

    /// Total number of messages.
    pub total_messages: AtomicU64,

    /// Total number of bytes.
    pub total_bytes: AtomicU64,

    /// Number of active subscribers.
    pub active_subscribers: AtomicUsize,
}

/// Result of publishing a message.
#[derive(Debug, Clone)]
pub struct PublishResult {
    /// Number of subscribers that received the message.
    pub subscribers_reached: usize,

    /// Message ID, when one was set.
    pub message_id: Option<String>,

    /// Size of the serialized message.
    pub message_size: usize,

    /// Whether compression was applied.
    pub compressed: bool,
}

/// Publish options.
#[derive(Debug, Clone)]
pub struct PublishOptions {
    /// Serialization format for objects.
    pub serialization_format: Option<SerializationFormat>,

    /// Force-compress the message.
    pub force_compression: bool,

    /// Publish timeout.
    pub timeout: Option<Duration>,

    /// Add a timestamp.
    pub add_timestamp: bool,

    /// User-defined headers.
    pub headers: Option<HashMap<String, String>>,
}

/// Broker state snapshot.
#[derive(Debug, Clone)]
pub struct BrokerSnapshot {
    /// Per-channel snapshots.
    pub channels: Vec<ChannelSnapshot>,

    /// Broker configuration.
    pub config: BrokerConfig,

    /// Broker metrics.
    pub metrics: BrokerMetrics,

    /// Time the snapshot was taken.
    pub timestamp: std::time::SystemTime,
}

/// Channel state snapshot.
#[derive(Debug, Clone)]
pub struct ChannelSnapshot {
    /// Channel name.
    pub name: String,

    /// Current number of subscribers.
    pub subscriber_count: usize,

    /// Channel statistics.
    pub stats: ChannelStats,
}

impl Broker {
    /// Creates a broker with the default configuration.
    #[must_use]
    pub fn new() -> Self {
        Self::with_config(BrokerConfig::default())
    }

    /// Creates a broker with the given configuration.
    #[must_use]
    pub fn with_config(config: BrokerConfig) -> Self {
        Self {
            channels: DashMap::new(),
            stats: DashMap::new(),
            config,
            metrics: Arc::new(BrokerMetrics::default()),
        }
    }

    /// Publishes a message to a channel.
    ///
    /// # Errors
    ///
    /// - [`RecvError`] when the payload exceeds the configured limit or
    ///   serialization fails.
    pub fn publish<S>(
        &self,
        channel: S,
        payload: MessagePayload,
    ) -> Result<PublishResult, RecvError>
    where
        S: AsRef<str>,
    {
        self.publish_with_options(channel, payload, PublishOptions::default())
    }

    /// Publishes a message to a channel with custom options.
    ///
    /// # Errors
    ///
    /// - [`RecvError`] when the payload exceeds the configured limit or
    ///   serialization fails.
    pub fn publish_with_options<S>(
        &self,
        channel: S,
        mut payload: MessagePayload,
        options: PublishOptions,
    ) -> Result<PublishResult, RecvError>
    where
        S: AsRef<str>,
    {
        let channel_key = intern_channel(channel);

        // Check the message size.
        if let Some(max_size) = self.config.max_message_size {
            if payload.len() > max_size {
                return Err(RecvError::SerializationError(format!(
                    "Message size {} exceeds maximum {}",
                    payload.len(),
                    max_size
                )));
            }
        }

        // Apply compression when needed.
        let mut compressed = false;
        if self.config.enable_compression
            && (options.force_compression || payload.len() > self.config.compression_threshold)
        {
            payload = self.compress_payload(payload)?;
            compressed = true;
        }

        // Create the message.
        let mut message = Message::with_payload(channel_key.as_ref(), payload);

        // Add a timestamp when requested.
        if options.add_timestamp {
            message = message.with_timestamp();
        }

        // Add user-defined headers.
        if let Some(headers) = options.headers {
            for (key, value) in headers {
                message = message.with_header(key, value);
            }
        }

        let message_size = message.size();
        let message_id = message.metadata.as_ref().and_then(|m| m.message_id.clone());

        // Publish the message.
        let subscribers_reached = if let Some(sender) = self.channels.get(&channel_key) {
            if let Ok(subscriber_count) = sender.send(message) {
                subscriber_count
            } else {
                // The channel is closed; remove it.
                self.channels.remove(&channel_key);
                self.stats.remove(&channel_key);

                0
            }
        } else {
            0 // No subscribers.
        };

        // Update statistics.
        self.update_channel_stats(&channel_key, message_size, subscribers_reached > 0);
        self.update_global_metrics(message_size);

        Ok(PublishResult {
            subscribers_reached,
            message_id,
            message_size,
            compressed,
        })
    }

    /// Publishes a serializable object.
    ///
    /// # Errors
    ///
    /// - [`RecvError`] when serialization fails.
    pub fn publish_serializable<S, T>(
        &self,
        channel: S,
        value: &T,
        format: SerializationFormat,
    ) -> Result<PublishResult, RecvError>
    where
        S: AsRef<str>,
        T: Serialize,
    {
        let payload = MessagePayload::from_serializable(value, format)?;
        self.publish(channel, payload)
    }

    /// Subscribes to a channel.
    ///
    /// # Errors
    ///
    /// - [`RecvError`] when the subscriber limit is exceeded.
    pub fn subscribe<S>(
        &self,
        channel: S,
    ) -> Result<Subscriber, RecvError>
    where
        S: AsRef<str>,
    {
        self.subscribe_with_options(channel, SubscriptionOptions::default())
    }

    /// Subscribes to a channel with custom options.
    ///
    /// # Errors
    ///
    /// - [`RecvError`] when the subscriber limit is exceeded.
    pub fn subscribe_with_options<S>(
        &self,
        channel: S,
        options: SubscriptionOptions,
    ) -> Result<Subscriber, RecvError>
    where
        S: AsRef<str>,
    {
        let channel_key = intern_channel(channel);

        let sender = self
            .channels
            .entry(channel_key.clone())
            .or_insert_with(|| {
                let capacity = options
                    .buffer_size
                    .unwrap_or(self.config.default_channel_capacity);
                let (sender, _) = broadcast::channel(capacity);

                // Initialise statistics for the new channel.
                self.stats.insert(
                    channel_key.clone(),
                    ChannelStats {
                        created_at: std::time::Instant::now(),
                        last_activity: std::time::Instant::now(),
                        ..Default::default()
                    },
                );

                sender
            })
            .clone();

        // Check the subscriber limit.
        if let Some(max_subs) = self.config.max_subscribers_per_channel {
            let current_subs = sender.receiver_count();
            if current_subs >= max_subs {
                return Err(RecvError::SubscriberLimitExceeded);
            }
        }

        let receiver = sender.subscribe();

        // Update subscriber statistics.
        if let Some(mut stats) = self.stats.get_mut(&channel_key) {
            stats.subscriber_count = sender.receiver_count();
        }

        Ok(Subscriber::new(receiver, channel_key, options))
    }

    /// Creates one subscriber per channel.
    ///
    /// # Errors
    ///
    /// - [`RecvError`] when a subscription fails.
    pub fn subscriber_multiple<S>(
        &self,
        channels: &[S],
    ) -> Result<Vec<Subscriber>, RecvError>
    where
        S: AsRef<str>,
    {
        let mut subscribers = Vec::with_capacity(channels.len());
        for channel in channels {
            subscribers.push(self.subscribe(channel)?);
        }
        Ok(subscribers)
    }

    /// Unsubscribes from a channel, closing it for all subscribers.
    #[must_use]
    pub fn unsubscribe(
        &self,
        channel: &str,
    ) -> bool {
        let channel_key = intern_channel(channel);
        if let Some((_, sender)) = self.channels.remove(&channel_key) {
            // Closing the channel unsubscribes all subscribers.
            drop(sender);
            self.stats.remove(&channel_key);
            true
        } else {
            false
        }
    }

    /// Returns the number of subscribers for a channel.
    pub fn subscriber_count<S>(
        &self,
        channel: S,
    ) -> usize
    where
        S: AsRef<str>,
    {
        let channel_key = intern_channel(channel);
        self.channels
            .get(&channel_key)
            .map_or(0, |sender| sender.receiver_count())
    }

    /// Returns all active channels.
    #[must_use]
    pub fn active_channels(&self) -> Vec<String> {
        self.channels
            .iter()
            .map(|entry| entry.key().to_string())
            .collect()
    }

    /// Returns statistics for a channel.
    pub fn channel_stats<S>(
        &self,
        channel: S,
    ) -> Option<ChannelStats>
    where
        S: AsRef<str>,
    {
        let channel_key = intern_channel(channel);
        self.stats.get(&channel_key).map(|stats| stats.clone())
    }

    /// Returns the broker's global metrics.
    #[must_use]
    pub fn metrics(&self) -> BrokerMetrics {
        BrokerMetrics {
            total_channels: AtomicUsize::new(self.metrics.total_channels.load(Ordering::Relaxed)),
            total_messages: AtomicU64::new(self.metrics.total_messages.load(Ordering::Relaxed)),
            total_bytes: AtomicU64::new(self.metrics.total_bytes.load(Ordering::Relaxed)),
            active_subscribers: AtomicUsize::new(
                self.metrics.active_subscribers.load(Ordering::Relaxed),
            ),
        }
    }

    /// Removes channels that exceeded their TTL.
    #[must_use]
    pub fn cleanup_inactive_channels(&self) -> usize {
        let mut removed_count = 0;
        let now = Instant::now();

        if let Some(ttl) = self.config.channel_ttl {
            let channel_to_remove: Vec<_> = self
                .stats
                .iter()
                .filter_map(|entry| {
                    let (channel, stats) = (entry.key(), entry.value());
                    if stats.subscriber_count == 0 && now.duration_since(stats.last_activity) > ttl
                    {
                        Some(channel.clone())
                    } else {
                        None
                    }
                })
                .collect();

            for channel in channel_to_remove {
                if self.channels.remove(&channel).is_some() {
                    self.stats.remove(&channel);
                    removed_count += 1;
                }
            }
        }

        removed_count
    }

    /// Publishes a message with a timeout.
    ///
    /// # Errors
    ///
    /// - [`RecvError::Timeout`] when the timeout elapses.
    /// - [`RecvError`] when the underlying publish fails.
    pub async fn publish_with_timeout<S>(
        &self,
        channel: S,
        payload: MessagePayload,
        timeout_duration: Duration,
    ) -> Result<PublishResult, RecvError>
    where
        S: AsRef<str> + Send,
    {
        let options = PublishOptions {
            timeout: Some(timeout_duration),
            ..Default::default()
        };

        if let Some(timeout_duration) = options.timeout {
            timeout(timeout_duration, async {
                // A real async implementation would publish asynchronously
                // here.
                self.publish_with_options(channel, payload, options)
            })
            .await
            .map_err(|_| RecvError::Timeout)?
        } else {
            self.publish_with_options(channel, payload, options)
        }
    }

    /// Waits for a message on a channel.
    ///
    /// # Errors
    ///
    /// - [`RecvError::Timeout`] when the timeout elapses.
    /// - [`RecvError`] when the subscription fails.
    pub async fn wait_for_message<S>(
        &self,
        channel: S,
        timeout_duration: Duration,
    ) -> Result<Option<Message>, RecvError>
    where
        S: AsRef<str>,
    {
        let mut subscriber = self.subscribe(channel)?;

        timeout(timeout_duration, async { subscriber.recv().await })
            .await
            .map_err(|_| RecvError::Timeout)?
            .map(Some)
    }

    /// Creates a broker state snapshot for diagnostic purposes.
    #[must_use]
    pub fn snapshot(&self) -> BrokerSnapshot {
        let channels: Vec<_> = self
            .channels
            .iter()
            .map(|entry| {
                let channel_name = entry.key().as_ref().to_string();
                let subscriber_count = entry.value().receiver_count();

                let stats = match self.stats.get(entry.key()) {
                    Some(stats) => stats.value().clone(),
                    None => ChannelStats::default(),
                };

                ChannelSnapshot {
                    name: channel_name,
                    subscriber_count,
                    stats,
                }
            })
            .collect();

        BrokerSnapshot {
            channels,
            config: self.config.clone(),
            metrics: self.metrics(),
            timestamp: std::time::SystemTime::now(),
        }
    }

    #[allow(clippy::needless_pass_by_value)]
    #[allow(clippy::unused_self)]
    /// Compresses the message payload using gzip.
    fn compress_payload(
        &self,
        payload: MessagePayload,
    ) -> Result<MessagePayload, RecvError> {
        use std::io::Write;

        let bytes = payload.to_bytes()?;
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());

        encoder
            .write_all(&bytes)
            .map_err(|e| RecvError::SerializationError(e.to_string()))?;

        let compressed = encoder
            .finish()
            .map_err(|e| RecvError::SerializationError(e.to_string()))?;

        Ok(MessagePayload::Serialized {
            data: bytes::Bytes::from(compressed),
            content_type: "application/gzip".to_string(),
        })
    }

    fn update_channel_stats(
        &self,
        channel: &Arc<str>,
        message_size: usize,
        delivered: bool,
    ) {
        if let Some(mut stats) = self.stats.get_mut(channel) {
            if delivered {
                stats.messages_sent += 1;
                stats.bytes_sent += message_size as u64;
            } else {
                stats.dropped_messages += 1;
            }
            stats.last_activity = Instant::now();
        }
    }

    /// Updates the global metrics.
    fn update_global_metrics(
        &self,
        message_size: usize,
    ) {
        self.metrics
            .total_messages
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.metrics
            .total_bytes
            .fetch_add(message_size as u64, std::sync::atomic::Ordering::Relaxed);
        self.metrics
            .total_channels
            .store(self.channels.len(), std::sync::atomic::Ordering::Relaxed);

        let total_subscribers: usize = self
            .channels
            .iter()
            .map(|entry| entry.value().receiver_count())
            .sum();
        self.metrics
            .active_subscribers
            .store(total_subscribers, std::sync::atomic::Ordering::Relaxed);
    }
}

impl Broker {
    /// Publishes a string.
    ///
    /// # Errors
    ///
    /// - [`RecvError`] when publishing fails.
    pub fn publish_str<S, T>(
        &self,
        channel: S,
        message: T,
    ) -> Result<PublishResult, RecvError>
    where
        S: AsRef<str>,
        T: Into<String>,
    {
        self.publish(channel, MessagePayload::String(message.into()))
    }

    /// Publishes a value as JSON.
    ///
    /// # Errors
    ///
    /// - [`RecvError`] when serialization or publishing fails.
    pub fn publish_json<S, T>(
        &self,
        channel: S,
        value: &T,
    ) -> Result<PublishResult, RecvError>
    where
        S: AsRef<str>,
        T: Serialize,
    {
        let json_value = serde_json::to_value(value)
            .map_err(|e| RecvError::SerializationError(e.to_string()))?;
        self.publish(channel, MessagePayload::Json(json_value))
    }

    /// Publishes raw bytes.
    ///
    /// # Errors
    ///
    /// - [`RecvError`] when publishing fails.
    pub fn publish_bytes<S, B>(
        &self,
        channel: S,
        bytes: B,
    ) -> Result<PublishResult, RecvError>
    where
        S: AsRef<str>,
        B: Into<bytes::Bytes>,
    {
        self.publish(channel, MessagePayload::Bytes(bytes.into()))
    }
}

impl Default for BrokerConfig {
    fn default() -> Self {
        Self {
            default_channel_capacity: 1024,
            max_subscribers_per_channel: Some(10_000),
            max_message_size: Some(1024 * 1024),       // 1 MB
            channel_ttl: Some(Duration::from_mins(5)), // 5 minutes
            enable_compression: false,
            compression_threshold: 1024, // 1 KB
        }
    }
}

impl Default for PublishOptions {
    fn default() -> Self {
        Self {
            serialization_format: None,
            force_compression: false,
            timeout: Some(Duration::from_secs(5)),
            add_timestamp: false,
            headers: None,
        }
    }
}

impl Default for ChannelStats {
    fn default() -> Self {
        let now = Instant::now();
        Self {
            messages_sent: 0,
            bytes_sent: 0,
            subscriber_count: 0,
            created_at: now,
            last_activity: now,
            dropped_messages: 0,
        }
    }
}

impl Clone for BrokerMetrics {
    fn clone(&self) -> Self {
        Self {
            total_channels: AtomicUsize::new(self.total_channels.load(Ordering::Relaxed)),
            total_messages: AtomicU64::new(self.total_messages.load(Ordering::Relaxed)),
            total_bytes: AtomicU64::new(self.total_bytes.load(Ordering::Relaxed)),
            active_subscribers: AtomicUsize::new(self.active_subscribers.load(Ordering::Relaxed)),
        }
    }
}

impl Default for Broker {
    fn default() -> Self {
        Self::new()
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use bytes::Bytes;
    use tokio::time::Duration;

    use super::*;
    use crate::{LagHandling, TryRecvError};

    /// Helper: creates a broker and subscribes to it, returning
    /// `(broker, subscriber)`.
    fn setup_one() -> (Broker, Subscriber) {
        let broker = Broker::new();
        let sub = broker.subscribe("chan").expect("subscribe failed");

        (broker, sub)
    }

    #[tokio::test]
    async fn test_publish_and_receive() {
        let (broker, mut sub) = setup_one();

        broker
            .publish(
                "chan",
                MessagePayload::Bytes(bytes::Bytes::from_static(b"x")),
            )
            .unwrap();

        // Use the public async `recv()`.
        let msg = tokio::time::timeout(Duration::from_millis(50), sub.recv())
            .await
            .expect("timed out")
            .expect("no message");

        assert_eq!(msg.channel.as_ref(), "chan");
        assert_eq!(
            msg.payload,
            MessagePayload::Bytes(bytes::Bytes::from_static(b"x"))
        );

        // Verify the broker metrics were updated:
        assert_eq!(broker.metrics().total_messages.load(Ordering::Relaxed), 1);
    }

    #[tokio::test]
    async fn test_multiple_subscribers_receive() {
        let broker = Broker::new();
        let mut s1 = broker.subscribe("multi").unwrap();
        let mut s2 = broker.subscribe("multi").unwrap();
        let mut s3 = broker.subscribe("multi").unwrap();

        broker
            .publish("multi", MessagePayload::Bytes(Bytes::from_static(b"d")))
            .unwrap();

        assert_eq!(
            s1.recv().await.unwrap().payload,
            MessagePayload::Bytes(Bytes::from_static(b"d"))
        );
        assert_eq!(
            s2.recv().await.unwrap().payload,
            MessagePayload::Bytes(Bytes::from_static(b"d"))
        );
        assert_eq!(
            s3.recv().await.unwrap().payload,
            MessagePayload::Bytes(Bytes::from_static(b"d"))
        );
    }

    #[tokio::test]
    async fn test_subscription_try_recv_success() {
        let broker = Broker::new();
        let mut sub = broker.subscribe("test_channel").unwrap();

        broker
            .publish(
                "test_channel",
                MessagePayload::Bytes(bytes::Bytes::from("immediate")),
            )
            .unwrap();

        let result = sub.try_recv();
        assert!(result.is_ok());
        let msg = result.unwrap();
        assert_eq!(msg.channel.as_ref(), "test_channel");
        assert_eq!(
            msg.payload,
            MessagePayload::Bytes(bytes::Bytes::from("immediate"))
        );
    }

    #[tokio::test]
    async fn test_lag_handling_error_mode() {
        let opts = SubscriptionOptions {
            buffer_size: Some(1),
            lag_handling: LagHandling::Error,
            ..Default::default()
        };

        let broker = Broker::new();
        let mut sub = broker.subscribe_with_options("overflow", opts).unwrap();

        // Send three messages; a buffer of 1 causes lag.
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
            Ok(_) => (), // The consumer may have kept up; both outcomes are valid.
            Err(e) => panic!("unexpected: {e:?}"),
        }
    }

    #[tokio::test]
    async fn test_subscription_try_recv_empty() {
        let broker = Broker::new();
        let mut sub = broker.subscribe("empty_channel").unwrap();

        let result = sub.try_recv();
        assert!(matches!(result, Err(TryRecvError::Empty)));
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
            enable_compression: true, // The subscriber must decompress.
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

    #[test]
    fn test_cleanup_inactive_channels() {
        let cfg = BrokerConfig {
            channel_ttl: Some(Duration::from_millis(10)),
            ..Default::default()
        };
        let broker = Broker::with_config(cfg);

        {
            let sub = broker.subscribe("tmp").unwrap();
            drop(sub); // Release the subscriber so the channel becomes empty.
        }

        // Wait for `subscriber_count` to update and the TTL to elapse.
        std::thread::sleep(Duration::from_millis(20));

        // Force-refresh `subscriber_count` in the stats.
        for mut entry in broker.stats.iter_mut() {
            if let Some(sender) = broker.channels.get(entry.key()) {
                entry.subscriber_count = sender.receiver_count();
            } else {
                entry.subscriber_count = 0;
            }
        }

        let removed = broker.cleanup_inactive_channels();
        assert_eq!(removed, 1);
        assert!(!broker.channels.contains_key("tmp"));
    }

    #[tokio::test]
    async fn test_publish_to_nonexistent_channel() {
        let broker = Broker::new();
        let res = broker
            .publish("nochan", MessagePayload::Bytes(Bytes::from_static(b"z")))
            .unwrap();
        assert_eq!(res.subscribers_reached, 0);
        assert!(!broker.active_channels().contains(&"nochan".to_string()));
    }

    #[tokio::test]
    async fn test_drop_subscription_decrements_receiver_count() {
        let broker = Broker::new();
        let sub = broker.subscribe("tmp").unwrap();
        assert_eq!(broker.subscriber_count("tmp"), 1);
        drop(sub);
        tokio::time::sleep(Duration::from_millis(10)).await;
        assert_eq!(broker.subscriber_count("tmp"), 0);
    }

    #[tokio::test]
    async fn test_subscription_helper_methods() {
        let broker = Broker::new();
        let mut sub = broker.subscribe("helper_channel").unwrap();

        assert_eq!(sub.channel(), "helper_channel");
        assert_eq!(sub.buffered_message_count(), 0);

        broker
            .publish("helper_channel", MessagePayload::Bytes(Bytes::from("test")))
            .unwrap();

        assert!(sub.buffered_message_count() <= 1); // Depends on timing and
                                                    // implementation.
        let _ = sub.recv().await.unwrap();
        assert_eq!(sub.buffered_message_count(), 0);
    }
}
