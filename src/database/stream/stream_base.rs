//! Append-only stream of time-ordered entries.
//!
//! Provides [`StreamId`] identifiers, [`StreamEntry`] values, and the
//! [`Stream`] collection with insertion, range queries, and ordered iteration.

use std::{
    collections::{HashMap, VecDeque},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

use crate::Value;

/// A unique identifier for a stream entry.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct StreamId {
    /// The entry creation time in milliseconds since the Unix epoch
    pub ms_time: u64,

    /// The sequence number within the millisecond timestamp
    pub sequence: u64,
}

/// A single entry stored in a stream.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StreamEntry {
    /// The unique identifier of this entry
    pub id: StreamId,

    /// The entry's field-value data, keyed by field name
    pub data: HashMap<String, Value>,
}

/// An ordered collection of stream entries.
#[derive(Debug, Default)]
pub struct Stream {
    /// Entries in insertion order
    entries: VecDeque<StreamEntry>,

    /// Atomic counter used to generate sequence numbers
    next_sequence: AtomicU64,
}

impl Stream {
    /// Creates an empty stream.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            entries: VecDeque::new(),
            next_sequence: AtomicU64::new(1),
        }
    }

    /// Appends a new entry to the stream and returns its generated ID.
    pub fn add(
        &mut self,
        data: HashMap<String, Value>,
    ) -> StreamId {
        let ms_time = Self::current_millis();
        // Obtain the next sequence atomically (using Relaxed ordering).
        let sequence = self.next_sequence.fetch_add(1, Ordering::Relaxed);
        let id = StreamId { ms_time, sequence };

        self.entries.push_back(StreamEntry {
            id: id.clone(),
            data,
        });

        id
    }

    /// Returns the entries whose IDs fall within the inclusive range
    /// `[start, end]`.
    pub fn range(
        &self,
        start: &StreamId,
        end: &StreamId,
    ) -> Vec<&StreamEntry> {
        self.entries
            .iter()
            .filter(|entry| entry.id >= *start && entry.id <= *end)
            .collect()
    }

    /// Returns an iterator over all entries in insertion order.
    pub fn iter(&self) -> impl Iterator<Item = &StreamEntry> {
        self.entries.iter()
    }

    /// Returns the number of entries in the stream.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns whether the stream contains no entries.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Returns the current system time in milliseconds since the Unix epoch.
    ///
    /// # Panics
    ///
    /// Panics if the system clock is set before the Unix epoch.
    fn current_millis() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("Time went backwards")
            .as_millis() as u64
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use super::*;

    fn make_entry(
        key: &str,
        val: i64,
    ) -> HashMap<String, Value> {
        let mut hm = HashMap::new();

        hm.insert(key.to_string(), Value::Int(val));

        hm
    }

    #[test]
    fn test_new_is_empty() {
        let stream = Stream::new();

        assert!(stream.is_empty());
        assert_eq!(stream.len(), 0);
    }

    #[test]
    fn test_iter_yields_entries_in_order() {
        let mut stream = Stream::new();
        let data1 = make_entry("x", 10);
        let data2 = make_entry("y", 20);
        let id1 = stream.add(data1.clone());
        let id2 = stream.add(data2.clone());
        let entries: Vec<_> = stream.iter().collect();

        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].id, id1);
        assert_eq!(entries[1].id, id2);
        assert_eq!(entries[0].data.get("x"), Some(&Value::Int(10)));
        assert_eq!(entries[1].data.get("y"), Some(&Value::Int(20)));
    }

    #[test]
    fn test_add_increments_and_len() {
        let mut stream = Stream::new();
        let data1 = make_entry("a", 1);
        let data2 = make_entry("b", 2);
        let id1 = stream.add(data1.clone());

        assert!(!stream.is_empty());
        assert_eq!(stream.len(), 1);

        let id2 = stream.add(data2.clone());

        assert_eq!(stream.len(), 2);
        assert!(id2.ms_time >= id1.ms_time, "ms_time должно идти вперед");

        if id2.ms_time == id1.ms_time {
            assert_eq!(id2.sequence, id1.sequence + 1);
        } else {
            assert!(id2.sequence >= 1);
        }
    }

    #[test]
    fn test_range_limits_entries() {
        let mut stream = Stream::new();
        let data1 = make_entry("kin", 100);
        let data2 = make_entry("dza", 200);
        let data3 = make_entry("kuu", 300);
        let id1 = stream.add(data1.clone());
        let id2 = stream.add(data2.clone());
        let id3 = stream.add(data3.clone());
        // Диапазон от id1 до id2 должен содержать первые две записи
        let slice = stream.range(&id1, &id2);

        assert_eq!(slice.len(), 2);
        assert_eq!(slice[0].id, id1);
        assert_eq!(slice[1].id, id2);

        // Диапазон от id2 до id3 должен содержать последние две записи
        let slice2 = stream.range(&id2, &id3);

        assert_eq!(slice2.len(), 2);
        assert_eq!(slice2[0].id, id2);
        assert_eq!(slice2[1].id, id3);

        // Диапазон от минимального до максимального id должен вернуть все записи
        let before = StreamId {
            ms_time: 0,
            sequence: 0,
        };
        let after = StreamId {
            ms_time: u64::MAX,
            sequence: u64::MAX,
        };
        let full = stream.range(&before, &after);

        assert_eq!(full.len(), 3);
    }
}
