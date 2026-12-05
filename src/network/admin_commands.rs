//! Administrative commands for inspecting and managing connections.

use std::sync::Arc;

use crate::network::connection_registry::ConnectionRegistry;

/// Administrative commands for managing and inspecting connections.
///
/// Wraps [`ConnectionRegistry`] and exposes text handlers that return
/// ZSP-formatted strings.
pub struct AdminCommands {
    /// Shared connection registry.
    registry: Arc<ConnectionRegistry>,
}

impl AdminCommands {
    /// Creates a new administrative command handler.
    #[must_use]
    pub const fn new(registry: Arc<ConnectionRegistry>) -> Self {
        Self { registry }
    }

    /// Returns the connected clients in a ZSP-like format.
    ///
    /// The format matches what the `CLIENT LIST` client command expects.
    ///
    /// # Returns
    ///
    /// - `String`: element count followed by one bulk string per connection.
    #[must_use]
    pub fn handle_client_list(&self) -> String {
        use std::fmt::Write as _;

        let snapshots = self.registry.all_snapshots();

        if snapshots.is_empty() {
            return "*0\r\n".to_string();
        }

        let mut response = format!("*{}\r\n", snapshots.len());

        for snapshot in snapshots {
            let info = format!(
                "id={} addr={} state={} uptime={} idle={} cmd={} sent={} recv={}{}",
                snapshot.connection_id,
                snapshot.client_addr,
                snapshot.state,
                snapshot.uptime_secs,
                snapshot.idle_secs,
                snapshot.commands_processed,
                snapshot.bytes_sent,
                snapshot.bytes_received,
                snapshot
                    .username
                    .as_ref()
                    .map_or_else(String::new, |u| format!(" user={u}"))
            );

            write!(response, "${}\r\n{}\r\n", info.len(), info)
                .expect("writing to String cannot fail");
        }

        response
    }

    /// Returns detailed information about a single connection.
    ///
    /// When the connection exists, returns a multi-line human-readable block;
    /// otherwise returns an error response.
    ///
    /// # Returns
    ///
    /// - `String`: a bulk string with the details.
    /// - An `-ERR` string when the connection does not exist.
    #[must_use]
    pub fn handle_client_info(
        &self,
        connection_id: u32,
    ) -> String {
        match self.registry.get_snapshot(connection_id) {
            Some(snapshot) => {
                let info = format!(
                    "Connection ID: {}\n\
                             Client Address: {}\n\
                             State: {}\n\
                             Uptime: {} seconds\n\
                             Idle Time: {} seconds\n\
                             Commands Processed: {}\n\
                             Bytes Sent: {}\n\
                             Bytes Received: {}\n\
                             Username: {}",
                    snapshot.connection_id,
                    snapshot.client_addr,
                    snapshot.state,
                    snapshot.uptime_secs,
                    snapshot.idle_secs,
                    snapshot.commands_processed,
                    snapshot.bytes_sent,
                    snapshot.bytes_received,
                    snapshot.username.unwrap_or_else(|| "N/A".to_string())
                );

                format!("${}\r\n{}\r\n", info.len(), info)
            }
            None => "-ERR Connection not found\r\n".to_string(),
        }
    }

    /// Returns the username associated with a connection.
    ///
    /// Returns the name as a bulk string when set, otherwise a ZSP null.
    ///
    /// # Returns
    ///
    /// - `String`: the name as a bulk string, or `"$-1\r\n"` when unset.
    /// - An `-ERR` string when the connection does not exist.
    #[must_use]
    pub fn handle_client_getname(
        &self,
        connection_id: u32,
    ) -> String {
        match self.registry.get_snapshot(connection_id) {
            Some(snapshot) => {
                if let Some(username) = snapshot.username {
                    format!("${}\r\n{}\r\n", username.len(), username)
                } else {
                    "$-1\r\n".to_string()
                }
            }
            None => "-ERR Connection not found\r\n".to_string(),
        }
    }

    /// Returns global server statistics as a bulk response.
    #[must_use]
    pub fn handle_server_stats(&self) -> String {
        let stats = self.registry.global_stats();

        let info = format!(
            "Active Connections: {}\n\
                     Total Commands: {}\n\
                     Total Bytes Sent: {}\n\
                     Total Bytes Received: {}\n\
                     Total Errors: {}",
            stats.active_connections,
            stats.total_commands,
            stats.total_bytes_sent,
            stats.total_bytes_received,
            stats.total_errors
        );

        format!("${}\r\n{}\r\n", info.len(), info)
    }

    /// Returns the number of active connections as a ZSP integer.
    ///
    /// # Returns
    ///
    /// - `String`: an integer response in the form `:<count>\r\n`.
    #[must_use]
    pub fn handle_client_count(&self) -> String {
        let count = self.registry.active_count();

        format!(":{count}\r\n")
    }

    /// Returns the connections associated with the given IP.
    #[must_use]
    pub fn handle_client_by_ip(
        &self,
        ip: &str,
    ) -> String {
        use std::fmt::Write as _;

        let snapshots = self.registry.snapshots_by_ip(ip);

        if snapshots.is_empty() {
            return "*0\r\n".to_string();
        }

        let mut response = format!("*{}\r\n", snapshots.len());

        for snapshot in snapshots {
            let info = format!(
                "id={} addr={} state={} uptime={} idle={} cmd={}",
                snapshot.connection_id,
                snapshot.client_addr,
                snapshot.state,
                snapshot.uptime_secs,
                snapshot.idle_secs,
                snapshot.commands_processed
            );

            write!(response, "${}\r\n{}\r\n", info.len(), info)
                .expect("writing to String cannot fail");
        }

        response
    }

    /// Parses and executes an administrative command.
    ///
    /// Supported commands:
    /// - `CLIENT LIST`, `CLIENT COUNT`, `CLIENT INFO <id>`, `CLIENT GETNAME
    ///   <id>`, `CLIENT BY IP <ip>`, `SERVER STATS`.
    ///
    /// # Returns
    ///
    /// - `Option<String>`: `Some(response)` when the command is recognized and
    ///   handled.
    /// - `None` when the command is not administrative.
    #[must_use]
    pub fn execute(
        &self,
        parts: &[&str],
    ) -> Option<String> {
        if parts.is_empty() {
            return None;
        }

        match (parts[0].to_uppercase().as_str(), parts.get(1)) {
            ("CLIENT", Some(&"LIST")) => Some(self.handle_client_list()),
            ("CLIENT", Some(&"COUNT")) => Some(self.handle_client_count()),
            ("CLIENT", Some(&"INFO")) if parts.len() >= 3 => {
                if let Ok(id) = parts[2].parse::<u32>() {
                    Some(self.handle_client_info(id))
                } else {
                    Some("-ERR Invalid connection ID\r\n".to_string())
                }
            }
            ("CLIENT", Some(&"GETNAME")) if parts.len() >= 3 => {
                if let Ok(id) = parts[2].parse::<u32>() {
                    Some(self.handle_client_getname(id))
                } else {
                    Some("-ERR Invalid connection ID\r\n".to_string())
                }
            }
            ("CLIENT", Some(&"BY")) if parts.len() >= 4 && parts[2].to_uppercase() == "IP" => {
                Some(self.handle_client_by_ip(parts[3]))
            }
            ("SERVER", Some(&"STATS")) => Some(self.handle_server_stats()),
            _ => None, // Not an admin command; skip it.
        }
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use std::net::SocketAddr;

    use super::*;

    #[test]
    fn test_client_count() {
        let registry = Arc::new(ConnectionRegistry::new());
        let admin = AdminCommands::new(registry.clone());

        assert_eq!(admin.handle_client_count(), ":0\r\n");

        let addr: SocketAddr = "127.0.0.1:1234".parse().unwrap();
        let _ = registry.register(addr);
        let _ = registry.register(addr);

        assert_eq!(admin.handle_client_count(), ":2\r\n");
    }

    #[test]
    fn test_client_list() {
        let registry = Arc::new(ConnectionRegistry::new());
        let admin = AdminCommands::new(registry.clone());

        let addr: SocketAddr = "127.0.0.1:1234".parse().unwrap();
        let (id1, info1) = registry.register(addr);
        let (id2, info2) = registry.register(addr);

        info1.record_command(100, 200);
        info2.record_command(200, 300);

        let response = admin.handle_client_list();
        assert!(response.starts_with("*2\r\n"));
        assert!(response.contains(&format!("id={id1}")));
        assert!(response.contains(&format!("id={id2}")));
    }

    #[test]
    fn test_client_info() {
        let registry = Arc::new(ConnectionRegistry::new());
        let admin = AdminCommands::new(registry.clone());

        let addr: SocketAddr = "127.0.0.1:1234".parse().unwrap();
        let (id, info) = registry.register(addr);

        info.record_command(100, 200);

        let response = admin.handle_client_info(id);
        assert!(response.contains("Connection ID:"));
        assert!(response.contains("127.0.0.1:1234"));
        assert!(response.contains("Commands Processed: 1"));
    }

    #[test]
    fn test_server_stats() {
        let registry = Arc::new(ConnectionRegistry::new());
        let admin = AdminCommands::new(registry.clone());

        let addr: SocketAddr = "127.0.0.1:1234".parse().unwrap();
        let (_, info1) = registry.register(addr);
        let (_, info2) = registry.register(addr);

        info1.record_command(100, 200);
        info2.record_command(50, 75);

        let response = admin.handle_server_stats();
        assert!(response.contains("Active Connections: 2"));
        assert!(response.contains("Total Commands: 2"));
    }

    #[test]
    fn test_execute_command() {
        let registry = Arc::new(ConnectionRegistry::new());
        let admin = AdminCommands::new(registry.clone());

        let addr: SocketAddr = "127.0.0.1:1234".parse().unwrap();
        let _ = registry.register(addr);

        // CLIENT COUNT
        let result = admin.execute(&["CLIENT", "COUNT"]);
        assert!(result.is_some());
        assert_eq!(result.unwrap(), ":1\r\n");

        // CLIENT LIST
        let result = admin.execute(&["CLIENT", "LIST"]);
        assert!(result.is_some());

        // SERVER STATS
        let result = admin.execute(&["SERVER", "STATS"]);
        assert!(result.is_some());

        // Unknown command.
        let result = admin.execute(&["UNKNOWN"]);
        assert!(result.is_none());
    }
}
