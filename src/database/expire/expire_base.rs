//! Time-to-live registry for expiring keys.
//!
//! [`ExpireMap`] stores per-key deadlines and lazily purges expired entries
//! using a min-heap ordered by deadline.

use std::{
    cmp::Reverse,
    collections::{BinaryHeap, HashMap},
    time::{Duration, Instant},
};

/// `ExpireMap` stores keys with a time-to-live (TTL) and automatically purges
/// expired entries.
///
/// Internally uses:
/// - `deadlines` for fast lookup of active keys.
/// - `queue` (a min-heap by time) for efficient purging.
pub struct ExpireMap {
    /// Active key deadlines.
    deadlines: HashMap<Vec<u8>, Instant>,

    /// Min-heap of deadlines used to find expired keys.
    queue: BinaryHeap<Reverse<(Instant, Vec<u8>)>>,
}

impl ExpireMap {
    /// Creates a new empty `ExpireMap`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            deadlines: HashMap::new(),
            queue: BinaryHeap::new(),
        }
    }

    /// Sets a time-to-live `ttl` for `key`.
    ///
    /// # Parameters
    /// - `key`: binary vector key.
    /// - `ttl`: duration after which the key expires.
    ///
    /// Stores `deadline = now + ttl` in `deadlines` and adds the deadline to
    /// the queue for later purging.
    pub fn set(
        &mut self,
        key: Vec<u8>,
        ttl: Duration,
    ) {
        let deadline = Instant::now() + ttl;

        self.deadlines.insert(key.clone(), deadline);
        self.queue.push(Reverse((deadline, key)));
    }

    /// Checks whether `key` is present and not expired.
    ///
    /// # Parameters
    /// - `key`: reference to the vector key.
    ///
    /// # Returns
    /// - `true` if the key exists and has not expired; otherwise `false`.
    ///
    /// Expired entries are purged automatically on each call.
    pub fn get(
        &mut self,
        key: &[u8],
    ) -> bool {
        self.purge();
        self.deadlines.contains_key(key)
    }

    /// Removes `key` if present, without waiting for its TTL.
    ///
    /// # Parameters
    /// - `key`: reference to the vector key.
    ///
    /// Note: because of how `BinaryHeap` works, the entry is not physically
    /// removed from the queue, but expired entries are ignored during `purge`.
    pub fn remove(
        &mut self,
        key: &[u8],
    ) {
        self.deadlines.remove(key);
        // BinaryHeap does not support removal by key, but this is fine:
        // expired keys are ignored during purge.
    }

    /// Removes all entries whose time-to-live has elapsed.
    ///
    /// # Returns
    /// The list of keys removed as expired.
    pub fn purge(&mut self) -> Vec<Vec<u8>> {
        let now = Instant::now();
        let mut expired = Vec::new();

        while let Some(Reverse((deadline, ref key))) = self.queue.peek() {
            if *deadline > now {
                break;
            }

            let key = key.clone();

            self.queue.pop();

            // If `deadlines` holds the same deadline and it is in the past,
            // remove the key.
            if let Some(sorted_deadline) = self.deadlines.get(&key) {
                if *sorted_deadline <= now {
                    self.deadlines.remove(&key);

                    expired.push(key);
                }
            }
        }

        expired
    }
}

impl Default for ExpireMap {
    /// Same as `ExpireMap::new()`.
    fn default() -> Self {
        Self::new()
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use std::thread::sleep;

    use super::*;

    fn key(s: &str) -> Vec<u8> {
        s.as_bytes().to_vec()
    }

    #[test]
    fn test_set_and_get() {
        let mut map = ExpireMap::new();

        map.set(key("foo"), Duration::from_secs(1));

        assert!(map.get(b"foo"));
        assert!(!map.get(b"bar"));
    }

    #[test]
    fn test_expire_after_duration() {
        let mut map = ExpireMap::new();

        map.set(key("expiring"), Duration::from_millis(100));

        assert!(map.get(b"expiring"));

        sleep(Duration::from_millis(120));

        assert!(!map.get(b"expiring"));
    }

    #[test]
    fn test_remove() {
        let mut map = ExpireMap::new();

        map.set(key("delete_me"), Duration::from_secs(10));

        assert!(map.get(b"delete_me"));

        map.remove(b"delete_me");

        assert!(!map.get(b"delete_me"));
    }

    #[test]
    fn test_purge_returns_expired_keys() {
        let mut map = ExpireMap::new();

        map.set(key("a"), Duration::from_millis(50));
        map.set(key("b"), Duration::from_secs(1));

        sleep(Duration::from_millis(70));

        let expired = map.purge();

        assert!(expired.contains(&key("a")));
        assert!(!expired.contains(&key("b")));
        assert!(!map.get(b"a"));
        assert!(map.get(b"b"));
    }

    #[test]
    fn test_reinsert_key_updates_deadline() {
        let mut map = ExpireMap::new();

        map.set(key("foo"), Duration::from_millis(50));

        sleep(Duration::from_millis(30));

        map.set(key("foo"), Duration::from_secs(1));

        sleep(Duration::from_millis(40));

        assert!(map.get(b"foo"));
    }

    #[test]
    fn test_default_impl() {
        let mut map = ExpireMap::default();

        assert!(!map.get(b"nope"));
    }
}
