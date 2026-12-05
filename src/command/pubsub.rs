//! Publish/subscribe commands for channel messaging and subscription
//! management.
//!
//! This module defines commands for subscribing to channels, publishing
//! messages, managing pattern-based subscriptions, and inspecting the
//! publish/subscribe subsystem.
//!
//! The available commands include:
//!
//! - [`SubscribeCommand`] subscribes to one or more channels.
//! - [`UnsubscribeCommand`] removes subscriptions to specified channels.
//! - [`PublishCommand`] publishes a message to a channel.
//! - [`PSubscribeCommand`] subscribes to channels matching glob-style patterns.
//! - [`PUnsubscribeCommand`] removes pattern-based subscriptions.
//! - [`PubSubCommand`] provides access to publish/subscribe introspection.
//!
//! The command types are defined, but most operations are not implemented yet.
//! `SUBSCRIBE` and `UNSUBSCRIBE` currently return [`Value::Null`],
//! `PUBLISH` returns [`Value::Int`] with a placeholder value, and the
//! pattern-based and introspection commands are unimplemented.

use crate::{CommandExecute, Value};

/// Subscribes the client to one or more channels.
#[derive(Debug)]
pub struct SubscribeCommand {
    /// Names of the channels to subscribe to
    pub channels: Vec<String>,
}

impl CommandExecute for SubscribeCommand {
    fn execute(
        &self,
        _store: &mut crate::StorageEngine,
    ) -> Result<crate::Value, crate::StoreError> {
        Ok(Value::Null)
    }

    fn command_name(&self) -> &'static str {
        "SUBSCRIBE"
    }
}

/// Unsubscribes the client from one or more channels.
#[derive(Debug)]
pub struct UnsubscribeCommand {
    /// Names of the channels to unsubscribe from
    pub channels: Vec<String>,
}

impl CommandExecute for UnsubscribeCommand {
    fn execute(
        &self,
        _store: &mut crate::StorageEngine,
    ) -> Result<Value, crate::StoreError> {
        Ok(Value::Null)
    }

    fn command_name(&self) -> &'static str {
        "UNSUBSCRIBE"
    }
}

/// Publishes a message to a channel.
#[derive(Debug)]
pub struct PublishCommand {
    /// Name of the channel to publish the message to.
    pub channel: String,

    /// Message payload to publish.
    pub message: Value,
}

impl CommandExecute for PublishCommand {
    fn execute(
        &self,
        _store: &mut crate::StorageEngine,
    ) -> Result<Value, crate::StoreError> {
        Ok(Value::Int(1))
    }

    fn command_name(&self) -> &'static str {
        "PUBLISH"
    }
}

/// Subscribes the client to channels matching one or more patterns.
#[derive(Debug)]
pub struct PSubscribeCommand {
    /// Glob-style channel patterns to subscribe to.
    pub patterns: Vec<String>,
}

impl CommandExecute for PSubscribeCommand {
    fn execute(
        &self,
        _store: &mut crate::StorageEngine,
    ) -> Result<Value, crate::StoreError> {
        unimplemented!("PSUBSCRIBE is not implemented yet")
    }

    fn command_name(&self) -> &'static str {
        "PSUBSCRIBE"
    }
}

/// Unsubscribes the client from channels matching one or more patterns.
#[derive(Debug)]
pub struct PUnsubscribeCommand {
    /// Glob-style channel patterns to unsubscribe from.
    pub patterns: Vec<String>,
}

impl CommandExecute for PUnsubscribeCommand {
    fn execute(
        &self,
        _store: &mut crate::StorageEngine,
    ) -> Result<Value, crate::StoreError> {
        unimplemented!("PUNSUBSCRIBE is not implemented yet")
    }

    fn command_name(&self) -> &'static str {
        "PUNSUBSCRIBE"
    }
}

/// Executes introspection commands for the publish/subscribe subsystem.
#[derive(Debug)]
pub struct PubSubCommand {
    /// Name of the `PUBSUB` subcommand to execute.
    pub subcommand: String,

    /// Arguments passed to the selected subcommand.
    pub args: Vec<String>,
}

impl CommandExecute for PubSubCommand {
    fn execute(
        &self,
        _store: &mut crate::StorageEngine,
    ) -> Result<Value, crate::StoreError> {
        unimplemented!("PUBSUB command is not implemented yet")
    }

    fn command_name(&self) -> &'static str {
        "PUBSUB"
    }
}
