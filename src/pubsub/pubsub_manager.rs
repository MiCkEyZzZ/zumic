//! High-level pub/sub manager stored inside the storage engine.

use crate::{Broker, MessagePayload, RecvError, Subscriber};

/// Pub/sub manager stored inside the storage engine.
#[derive(Debug)]
pub struct PubSubManager {
    /// Underlying message broker.
    broker: Broker,
}

impl PubSubManager {
    /// Creates a new pub/sub manager.
    pub fn new() -> Self {
        Self {
            broker: Broker::new(),
        }
    }

    /// Publishes raw bytes to a channel.
    pub fn publish_bytes<S: AsRef<str>>(
        &self,
        channel: S,
        payload: bytes::Bytes,
    ) -> Result<usize, RecvError> {
        let result = self
            .broker
            .publish(channel, MessagePayload::Bytes(payload))?;
        Ok(result.subscribers_reached)
    }

    /// Publishes a string to a channel.
    pub fn publish_string<S: AsRef<str>, T: Into<String>>(
        &self,
        channel: S,
        message: T,
    ) -> Result<usize, RecvError> {
        let result = self.broker.publish_str(channel, message)?;
        Ok(result.subscribers_reached)
    }

    /// Publishes JSON to a channel.
    pub fn publish_json<S: AsRef<str>, T: serde::Serialize>(
        &self,
        channel: S,
        value: &T,
    ) -> Result<usize, RecvError> {
        let result = self.broker.publish_json(channel, value)?;
        Ok(result.subscribers_reached)
    }

    /// Subscribes to an exact channel.
    pub fn subscribe<S: AsRef<str>>(
        &self,
        channel: S,
    ) -> Result<Subscriber, RecvError> {
        self.broker.subscribe(channel)
    }

    /// Subscribes to an exact channel with custom options.
    pub fn subscribe_with_options<S: AsRef<str>>(
        &self,
        channel: S,
        options: crate::pubsub::SubscriptionOptions,
    ) -> Result<Subscriber, RecvError> {
        self.broker.subscribe_with_options(channel, options)
    }

    /// Unsubscribes from a channel, closing it for all subscribers.
    pub fn unsubscribe(
        &self,
        channel: &str,
    ) -> bool {
        self.broker.unsubscribe(channel)
    }

    /// Returns the number of subscribers for a channel.
    pub fn subscriber_count<S: AsRef<str>>(
        &self,
        channel: S,
    ) -> usize {
        self.broker.subscriber_count(channel)
    }

    /// Returns all active channels.
    pub fn active_channels(&self) -> Vec<String> {
        self.broker.active_channels()
    }

    /// Returns statistics for a channel.
    pub fn channel_stats<S: AsRef<str>>(
        &self,
        channel: S,
    ) -> Option<crate::pubsub::ChannelStats> {
        self.broker.channel_stats(channel)
    }

    /// Returns the broker's global metrics.
    pub fn metrics(&self) -> crate::pubsub::BrokerMetrics {
        self.broker.metrics()
    }

    /// Removes inactive channels.
    pub fn cleanup_inactive_channels(&self) -> usize {
        self.broker.cleanup_inactive_channels()
    }

    /// Creates a snapshot of the broker state.
    pub fn snapshot(&self) -> crate::pubsub::BrokerSnapshot {
        self.broker.snapshot()
    }

    /// Deprecated compatibility method; use [`Self::publish_bytes`].
    #[deprecated(since = "0.1.0", note = "Use publish_bytes instead")]
    pub fn publish(
        &self,
        channel: &str,
        payload: bytes::Bytes,
    ) -> Result<usize, RecvError> {
        self.publish_bytes(channel, payload)
    }

    /// Deprecated compatibility method; use [`Self::unsubscribe`].
    #[deprecated(since = "0.1.0", note = "Use unsubscribe instead")]
    pub fn unsubscribe_all(
        &self,
        channel: &str,
    ) {
        self.unsubscribe(channel);
    }

    /// Deprecated compatibility method; use [`Self::metrics`].
    #[deprecated(since = "0.1.0", note = "Use metrics instead")]
    pub fn stats(&self) -> (usize, usize) {
        let metrics = self.broker.metrics();
        (
            metrics
                .total_messages
                .load(std::sync::atomic::Ordering::Relaxed) as usize,
            0, // `send_error_count` is not tracked by the new architecture.
        )
    }
}

impl Default for PubSubManager {
    fn default() -> Self {
        Self::new()
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bytes::Bytes;
    use serde_json::json;
    use tokio::time::timeout;

    use super::*;

    #[tokio::test]
    async fn test_publish_and_subscribe() {
        let manager = PubSubManager::new();
        let mut sub = manager.subscribe("news").unwrap();

        manager.publish_bytes("news", Bytes::from("hello")).unwrap();

        let msg = timeout(Duration::from_millis(100), sub.recv())
            .await
            .expect("timeout")
            .expect("no message");

        if let crate::pubsub::MessagePayload::Bytes(payload) = msg.payload {
            assert_eq!(payload, Bytes::from("hello"));
        } else {
            panic!("Expected Bytes payload");
        }
        assert_eq!(msg.channel.as_ref(), "news");
    }

    #[tokio::test]
    async fn test_publish_string() {
        let manager = PubSubManager::new();
        let mut sub = manager.subscribe("chat").unwrap();

        manager.publish_string("chat", "Hello, World!").unwrap();

        let msg = timeout(Duration::from_millis(100), sub.recv())
            .await
            .expect("timeout")
            .expect("no message");

        if let crate::pubsub::MessagePayload::String(content) = msg.payload {
            assert_eq!(content, "Hello, World!");
        } else {
            panic!("Expected String payload");
        }
    }

    #[tokio::test]
    async fn test_publish_json() {
        let manager = PubSubManager::new();
        let mut sub = manager.subscribe("events").unwrap();

        let data = json!({
            "event": "user_login",
            "user_id": 123
        });

        manager.publish_json("events", &data).unwrap();

        let msg = timeout(Duration::from_millis(100), sub.recv())
            .await
            .expect("timeout")
            .expect("no message");

        if let crate::pubsub::MessagePayload::Json(json_data) = msg.payload {
            assert_eq!(json_data["event"], "user_login");
            assert_eq!(json_data["user_id"], 123);
        } else {
            panic!("Expected Json payload");
        }
    }

    #[tokio::test]
    async fn test_multiple_subscribers() {
        let manager = PubSubManager::new();
        let mut sub1 = manager.subscribe("broadcast").unwrap();
        let mut sub2 = manager.subscribe("broadcast").unwrap();

        let subscriber_count = manager.subscriber_count("broadcast");
        assert_eq!(subscriber_count, 2);

        manager.publish_string("broadcast", "Hello all!").unwrap();

        let msg1 = timeout(Duration::from_millis(100), sub1.recv())
            .await
            .expect("timeout")
            .expect("no message");

        let msg2 = timeout(Duration::from_millis(100), sub2.recv())
            .await
            .expect("timeout")
            .expect("no message");

        // Both subscribers must receive the same message.
        assert_eq!(msg1.channel, msg2.channel);
        assert_eq!(msg1.payload, msg2.payload);
    }

    #[tokio::test]
    async fn test_unsubscribe() {
        let manager = PubSubManager::new();
        let mut sub = manager.subscribe("temp").unwrap();

        assert_eq!(manager.subscriber_count("temp"), 1);

        // Unsubscribe.
        assert!(manager.unsubscribe("temp"));

        // Publish a message.
        manager
            .publish_string("temp", "should not receive")
            .unwrap();

        // The subscriber must observe a closed channel.
        match timeout(Duration::from_millis(100), sub.recv()).await {
            Ok(Err(crate::RecvError::Closed)) => {
                // Expected behaviour.
            }
            Ok(Ok(_)) => panic!("Should not receive message after unsubscribe"),
            Err(_) => {
                // A timeout is also acceptable because the channel may simply be closed.
            }
            Ok(Err(e)) => panic!("Unexpected error: {e:?}"),
        }
    }

    #[tokio::test]
    async fn test_active_channels() {
        let manager = PubSubManager::new();

        assert_eq!(manager.active_channels().len(), 0);

        let _sub1 = manager.subscribe("channel1").unwrap();
        let _sub2 = manager.subscribe("channel2").unwrap();

        let active = manager.active_channels();
        assert_eq!(active.len(), 2);
        assert!(active.contains(&"channel1".to_string()));
        assert!(active.contains(&"channel2".to_string()));
    }

    #[tokio::test]
    async fn test_channel_stats() {
        let manager = PubSubManager::new();
        let mut sub = manager.subscribe("stats_test").unwrap();

        // Statistics must exist from the start.
        let stats = manager.channel_stats("stats_test");
        assert!(stats.is_some());

        // Publish a message.
        manager.publish_string("stats_test", "test").unwrap();
        let _msg = sub.recv().await.unwrap();

        // Statistics must be updated.
        let updated_stats = manager.channel_stats("stats_test").unwrap();
        assert!(updated_stats.messages_sent > 0);
    }

    #[test]
    fn test_global_metrics() {
        let manager = PubSubManager::new();
        let _sub = manager.subscribe("metrics_test").unwrap();

        manager.publish_string("metrics_test", "test").unwrap();

        let metrics = manager.metrics();
        assert!(
            metrics
                .total_messages
                .load(std::sync::atomic::Ordering::Relaxed)
                > 0
        );
    }

    #[tokio::test]
    async fn test_deprecated_methods() {
        let manager = PubSubManager::new();
        let mut sub = manager.subscribe("deprecated").unwrap();

        // Deprecated `publish` method.
        #[allow(deprecated)]
        manager.publish("deprecated", Bytes::from("test")).unwrap();

        let msg = sub.recv().await.unwrap();
        if let crate::pubsub::MessagePayload::Bytes(payload) = msg.payload {
            assert_eq!(payload, Bytes::from("test"));
        }

        // Deprecated `stats` method.
        #[allow(deprecated)]
        let (messages, errors) = manager.stats();
        assert!(messages > 0);
        assert_eq!(errors, 0); // Always 0 in the new architecture.

        // Deprecated `unsubscribe_all` method.
        #[allow(deprecated)]
        manager.unsubscribe_all("deprecated");
    }

    #[test]
    fn test_default_impl() {
        let default_manager = PubSubManager::default();
        let new_manager = PubSubManager::new();

        // Both must expose the same initial metrics.
        let default_metrics = default_manager.metrics();
        let new_metrics = new_manager.metrics();

        assert_eq!(
            default_metrics
                .total_messages
                .load(std::sync::atomic::Ordering::Relaxed),
            new_metrics
                .total_messages
                .load(std::sync::atomic::Ordering::Relaxed)
        );
    }
}
