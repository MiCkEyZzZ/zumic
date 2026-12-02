//! Validation and invariant-checking helpers for skip lists.
//!
//! Provides debug assertions, error-returning checks, and the shared
//! [`ValidationError`] type used by skip list implementations.

use std::fmt::Write;

/// Asserts that an invariant holds in debug builds.
#[macro_export]
macro_rules! debug_assert_invariant {
    ($cond:expr, $($arg:tt)*) => {
        #[cfg(debug_assertions)]
        {
            if !$cond {
                panic!("Invariant violation: {}", format!($($arg)*));
            }
        }
    };
}

/// Validates a condition and returns an error if validation fails.
#[macro_export]
macro_rules! validate {
    ($cond:expr, $err:expr) => {
        if !$cond {
            return Err($err);
        }
    };
}

/// Represents an error detected during skip list validation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValidationError {
    /// A node's level exceeds the configured maximum level
    InvalidLevel {
        /// The actual level assigned to the node
        node_level: usize,

        /// The maximum permitted level
        max_level: usize,
    },

    /// A node's forward-link vector has an unexpected number of entries.
    ForwardVectorMismatch {
        /// The expected number of forward links
        expected: usize,

        /// The actual number of forward links
        actual: usize,
    },

    /// The elements violate the skip list's required sort order
    SortOrderViolation {
        /// Additional details describing the ordering violation
        message: String,
    },

    /// The recorded list length differs from the number of nodes found
    LengthMismatch {
        /// The expected number of nodes
        expected: usize,

        /// The actual number of nodes found
        actual: usize,
    },

    /// A cycle was detected while traversing the skip list
    CyclicReference {
        /// Additional details describing the detected cycle
        message: String,
    },

    /// A backward link references an invalid or unexpected node
    InvalidBackwardLink {
        /// Additional details describing the invalid reference
        message: String,
    },
}

/// Contains structural statistics for a [`SkipList`].
#[derive(Debug, Clone, PartialEq)]
pub struct SkipListStatistics {
    /// The total number of nodes in the skip list
    pub node_count: usize,

    /// The number of nodes at each level
    pub level_distribution: Vec<usize>,

    /// The highest level currently present in the skip list
    pub current_max_level: usize,

    /// The maximum level supported by the skip list configuration
    pub max_possible_level: usize,

    /// The average level across all nodes
    pub average_level: f64,
}

impl SkipListStatistics {
    /// Creates a statistics snapshot for an empty skip list.
    #[must_use]
    pub fn empty(max_level: usize) -> Self {
        Self {
            node_count: 0,
            level_distribution: vec![0; max_level],
            current_max_level: 1,
            max_possible_level: max_level,
            average_level: 0.0,
        }
    }

    /// Recalculates the average node level from the level distribution.
    pub fn compute_average_level(&mut self) {
        if self.node_count == 0 {
            self.average_level = 0.0;
            return;
        }

        let total_levels: usize = self
            .level_distribution
            .iter()
            .enumerate()
            .map(|(level, &count)| (level + 1) * count)
            .sum();

        self.average_level = total_levels as f64 / self.node_count as f64;
    }

    /// Formats the statistics as a human-readable multi-line report.
    #[must_use]
    pub fn format_report(&self) -> String {
        let mut report = String::new();

        report.push_str("SkipList Statistics:\n");

        writeln!(report, "  Total nodes: {}", self.node_count).unwrap();
        writeln!(report, "  Current max level: {}", self.current_max_level).unwrap();
        writeln!(report, "  Max possible level: {}", self.max_possible_level).unwrap();
        writeln!(report, "  Average level: {:.2}", self.average_level).unwrap();

        report.push_str("  Level distribution:\n");

        for (level, &count) in self.level_distribution.iter().enumerate() {
            if count > 0 {
                let percentage = (count as f64 / self.node_count as f64) * 100.0;

                writeln!(
                    report,
                    "    Level {}: {} nodes ({:.1}%)",
                    level + 1,
                    count,
                    percentage
                )
                .unwrap();
            }
        }

        report
    }
}

impl std::fmt::Display for ValidationError {
    /// Formats the validation error as a human-readable message.
    fn fmt(
        &self,
        f: &mut std::fmt::Formatter<'_>,
    ) -> std::fmt::Result {
        match self {
            ValidationError::InvalidLevel {
                node_level,
                max_level,
            } => {
                write!(
                    f,
                    "Node level {node_level} exceeds maximum level {max_level}"
                )
            }
            ValidationError::ForwardVectorMismatch { expected, actual } => {
                write!(
                    f,
                    "Forward vector size mismatch: expected {expected}, got {actual}"
                )
            }
            ValidationError::SortOrderViolation { message } => {
                write!(f, "Sort order violation: {message}")
            }
            ValidationError::LengthMismatch { expected, actual } => {
                write!(f, "Length mismatch: expected {expected}, got {actual}")
            }
            ValidationError::CyclicReference { message } => {
                write!(f, "Cyclic reference detected: {message}")
            }
            ValidationError::InvalidBackwardLink { message } => {
                write!(f, "Invalid backward link: {message}")
            }
        }
    }
}

impl std::error::Error for ValidationError {}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_statistics_empty() {
        let stats = SkipListStatistics::empty(16);

        assert!(stats.average_level.abs() < f64::EPSILON);
        assert_eq!(stats.current_max_level, 1);
        assert!(stats.average_level.abs() < f64::EPSILON);
    }

    #[test]
    fn test_statistics_compute_average() {
        let mut stats = SkipListStatistics {
            node_count: 3,
            level_distribution: vec![1, 1, 1, 0],
            current_max_level: 3,
            max_possible_level: 4,
            average_level: 0.0,
        };

        stats.compute_average_level();

        assert!((stats.average_level - 2.0).abs() < f64::EPSILON);
    }

    #[test]
    fn test_validation_error_display() {
        let err = ValidationError::InvalidLevel {
            node_level: 20,
            max_level: 16,
        };

        assert!(err.to_string().contains("exceeds maximum level"));
    }
}
