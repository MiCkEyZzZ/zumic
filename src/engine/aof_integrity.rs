//! AOF entry integrity validation and repair support.

/// The result of validating an AOF record.
#[derive(Debug, Clone, PartialEq)]
pub enum ValidationResult {
    /// The record passed validation
    Valid,

    /// The record is corrupted because its checksum does not match
    Corrupted {
        /// The checksum stored in the record
        expected: u32,

        /// The checksum computed from the record payload
        actual: u32,
    },

    /// The record is truncated because it does not contain enough data
    Truncated,

    /// The record contains an unrecognized operation code
    UnknownOperation(u8),

    /// An unexpected end of file occurred while reading a length field
    UnexpectedEof,
}

/// The recovery strategy to use when repairing an AOF file.
#[derive(Debug, Clone, Copy)]
pub enum RepairMode {
    /// Skip corrupted records and continue processing
    Skip,

    /// Stop processing at the first validation error
    Strict,

    /// Attempt to recover truncated records
    Recover,
}

/// Computes CRC32 checksums for AOF records.
pub struct Crc32 {
    /// Precomputed lookup table used to calculate CRC32 checksums
    table: [u32; 256],
}

/// Statistics collected while validating AOF record integrity.
#[derive(Debug, Default, Clone)]
pub struct IntegrityStats {
    /// Total number of records checked
    pub checked: usize,

    /// Number of records that passed validation
    pub valid: usize,

    /// Number of records with checksum mismatches
    pub corrupted: usize,

    /// Number of truncated records, including unexpected EOF results
    pub truncated: usize,

    /// Number of records with unrecognized operation codes
    pub unknown_op: usize,

    /// Number of records skipped during processing
    pub skipped: usize,
}

/// Validator for AOF record integrity.
pub struct AofValidator {
    /// CRC32 calculator used for checksum computation and verification.
    crc32: Crc32,

    /// Integrity statistics accumulated during validation.
    stats: IntegrityStats,
}

/// The outcome and statistics of an AOF repair operation.
#[derive(Debug)]
pub struct RepairResult {
    /// Integrity statistics collected during the repair operation
    pub stats: IntegrityStats,

    /// Whether the AOF file was modified
    pub modified: bool,

    /// Messages describing validation errors and recovery actions
    pub messages: Vec<String>,
}

impl Crc32 {
    /// The reflected IEEE CRC-32 polynomial.
    const POLYNOMIAL: u32 = 0xEDB8_8320;

    /// Creates a CRC32 calculator and precomputes its lookup table.
    #[must_use]
    pub fn new() -> Self {
        let mut table = [0u32; 256];

        for (i, slot) in table.iter_mut().enumerate() {
            let mut crc = i as u32;

            for _ in 0..8 {
                if crc & 1 != 0 {
                    crc = (crc >> 1) ^ Self::POLYNOMIAL;
                } else {
                    crc >>= 1;
                }
            }

            *slot = crc;
        }

        Self { table }
    }

    /// Computes the CRC32 checksum of the supplied data.
    #[must_use]
    pub fn checksum(
        &self,
        data: &[u8],
    ) -> u32 {
        let mut crc = 0xFFFF_FFFF;

        for &byte in data {
            let table_index = ((crc ^ u32::from(byte)) & 0xFF) as usize;

            crc = (crc >> 8) ^ self.table[table_index];
        }

        crc ^ 0xFFFF_FFFF
    }

    /// Verifies a CRC32 checksum against the supplied data.
    #[must_use]
    pub fn verify(
        &self,
        data: &[u8],
        expected: u32,
    ) -> bool {
        self.checksum(data) == expected
    }
}

impl IntegrityStats {
    /// Updates the statistics using the result of validating an AOF record.
    pub const fn update(
        &mut self,
        result: &ValidationResult,
    ) {
        self.checked += 1;

        match result {
            ValidationResult::Valid => self.valid += 1,
            ValidationResult::Corrupted { .. } => self.corrupted += 1,
            ValidationResult::Truncated => self.truncated += 1,
            ValidationResult::UnknownOperation(_) => self.unknown_op += 1,
            ValidationResult::UnexpectedEof => {
                // EOF считаем как truncated
                self.truncated += 1;
            }
        }
    }

    /// Increments the number of skipped records.
    pub const fn skip_record(&mut self) {
        self.skipped += 1;
    }

    /// Returns the percentage of checked records that passed validation.
    #[must_use]
    pub fn success_rate(&self) -> f64 {
        if self.checked == 0 {
            return 100.0;
        }
        (self.valid as f64 / self.checked as f64) * 100.0
    }

    /// Reports whether the checksum corruption rate exceeds the critical
    /// threshold.
    #[must_use]
    pub fn has_critical_issues(&self) -> bool {
        if self.checked == 0 {
            return false;
        }
        let corruption_rate = self.corrupted as f64 / self.checked as f64 * 100.0;
        corruption_rate > 5.0
    }
}

impl AofValidator {
    /// Creates a new AOF validator with empty integrity statistics.
    #[must_use]
    pub fn new() -> Self {
        Self {
            crc32: Crc32::new(),
            stats: IntegrityStats::default(),
        }
    }

    /// Records that the current record was skipped.
    pub const fn mark_skipped(&mut self) {
        self.stats.skip_record();
    }

    /// Validates a single AOF record and updates the accumulated statistics.
    pub fn validate_record(
        &mut self,
        data: &[u8],
    ) -> ValidationResult {
        let result = self.validate_record_internal(data);

        self.stats.update(&result);

        result
    }

    /// Returns the statistics accumulated by this validator.
    #[must_use]
    pub const fn stats(&self) -> &IntegrityStats {
        &self.stats
    }

    /// Resets all accumulated integrity statistics to their default values.
    pub fn reset_stats(&mut self) {
        self.stats = IntegrityStats::default();
    }

    /// Computes the CRC32 checksum of an AOF payload.
    #[must_use]
    pub fn compute_checksum(
        &self,
        payload: &[u8],
    ) -> u32 {
        self.crc32.checksum(payload)
    }

    /// Validates the structure and checksum of a single AOF record.
    fn validate_record_internal(
        &self,
        data: &[u8],
    ) -> ValidationResult {
        // Minimum record size: op(1) + checksum(4) + key_len(4) = 9 bytes.
        if data.len() < 9 {
            return ValidationResult::Truncated;
        }

        // Position within the record data.
        let mut pos: usize = 0;

        // Read the operation.
        let op = data[pos];

        pos = match pos.checked_add(1) {
            Some(p) => p,
            None => return ValidationResult::Truncated,
        };

        // Check the operation type.
        if op != 1 && op != 2 {
            // Set = 1, Del = 2
            return ValidationResult::UnknownOperation(op);
        }

        // Read the checksum (4 bytes) — confirm there are 4 bytes after `pos`.
        let checksum_start = pos;

        if checksum_start
            .checked_add(4)
            .is_none_or(|end| end > data.len())
        {
            return ValidationResult::Truncated;
        }

        let expected_checksum = u32::from_be_bytes([
            data[checksum_start],
            data[checksum_start + 1],
            data[checksum_start + 2],
            data[checksum_start + 3],
        ]);

        // Advance `pos` past the checksum.
        pos = checksum_start + 4;

        // The rest of the record (for checksum computation) — the payload
        // starts after the checksum.
        let payload = &data[pos..];

        // Confirm there are enough bytes for the key length.
        if payload.len() < 4 {
            return ValidationResult::Truncated;
        }

        // Read the key length.
        let key_len = u32::from_be_bytes([payload[0], payload[1], payload[2], payload[3]]) as usize;

        // check 4 + key_len doesn't overflow and payload has enough bytes
        let Some(after_key) = 4usize.checked_add(key_len) else {
            return ValidationResult::Truncated;
        };

        if payload.len() < after_key {
            return ValidationResult::Truncated;
        }

        // For SET operations, check the value length.
        if op == 1 {
            // Need at least 4 more bytes for the value length after the key.
            let Some(need) = after_key.checked_add(4) else {
                return ValidationResult::Truncated;
            };

            if payload.len() < need {
                return ValidationResult::Truncated;
            }

            let val_len_pos = after_key;
            let val_len = u32::from_be_bytes([
                payload[val_len_pos],
                payload[val_len_pos + 1],
                payload[val_len_pos + 2],
                payload[val_len_pos + 3],
            ]) as usize;

            // compute total size and check overflow
            let Some(total) = val_len_pos
                .checked_add(4)
                .and_then(|p| p.checked_add(val_len))
            else {
                return ValidationResult::Truncated;
            };

            if payload.len() < total {
                return ValidationResult::Truncated;
            }
        }

        // Compute the checksum for the payload.
        let actual_checksum = self.crc32.checksum(payload);

        if actual_checksum == expected_checksum {
            ValidationResult::Valid
        } else {
            ValidationResult::Corrupted {
                expected: expected_checksum,
                actual: actual_checksum,
            }
        }
    }
}

impl Default for Crc32 {
    fn default() -> Self {
        Self::new()
    }
}

impl Default for AofValidator {
    fn default() -> Self {
        Self::new()
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_crc32_known_values() {
        let crc = Crc32::new();

        // Тестовые векторы для CRC32
        assert_eq!(crc.checksum(b""), 0);
        assert_eq!(crc.checksum(b"a"), 0xE8B7_BE43);
        assert_eq!(crc.checksum(b"abc"), 0x3524_41C2);
        assert_eq!(crc.checksum(b"message digest"), 0x2015_9D7F);
    }

    #[test]
    fn test_crc32_verify() {
        let crc = Crc32::new();
        let data = b"test data";
        let expected = crc.checksum(data);

        assert!(crc.verify(data, expected));
        assert!(!crc.verify(data, expected + 2));
    }

    #[test]
    fn test_validator_valid_set_record() {
        let mut validator = AofValidator::new();
        // Создаём валидную SET запись
        let key = b"test_key";
        let value = b"test_value";
        // Payload: key_len + key + val_len + value
        let mut payload = Vec::new();

        payload.extend_from_slice(&(key.len() as u32).to_be_bytes());
        payload.extend_from_slice(key);
        payload.extend_from_slice(&(value.len() as u32).to_be_bytes());
        payload.extend_from_slice(value);

        let checksum = validator.compute_checksum(&payload);
        // Полная запись: op + checksum + payload
        let mut record = Vec::new();

        record.push(1); // SET operation
        record.extend_from_slice(&checksum.to_be_bytes());
        record.extend_from_slice(&payload);

        let result = validator.validate_record(&record);

        assert_eq!(result, ValidationResult::Valid);
        assert_eq!(validator.stats().valid, 1);
    }

    #[test]
    fn test_validator_valid_del_record() {
        let mut validator = AofValidator::new();
        let key = b"abc";
        let mut payload = Vec::new();

        payload.extend_from_slice(&(key.len() as u32).to_be_bytes());
        payload.extend_from_slice(key);

        let checksum = validator.compute_checksum(&payload);
        let mut record = Vec::new();

        record.push(2); // DEL
        record.extend_from_slice(&checksum.to_be_bytes());
        record.extend_from_slice(&payload);

        let result = validator.validate_record(&record);

        assert_eq!(result, ValidationResult::Valid);
        assert_eq!(validator.stats().valid, 1);
    }

    #[test]
    fn test_validator_corrupted_checksum() {
        let mut validator = AofValidator::new();
        let key = b"test";
        let value = b"value";
        let mut payload = Vec::new();

        payload.extend_from_slice(&(key.len() as u32).to_be_bytes());
        payload.extend_from_slice(key);
        payload.extend_from_slice(&(value.len() as u32).to_be_bytes());
        payload.extend_from_slice(value);

        let wrong_checksum = 0xDEAD_BEEF_u32; // Неправильный checksum
        let mut record = Vec::new();

        record.push(1); // SET operation
        record.extend_from_slice(&wrong_checksum.to_be_bytes());
        record.extend_from_slice(&payload);

        let result = validator.validate_record(&record);

        assert!(matches!(result, ValidationResult::Corrupted { .. }));
        assert_eq!(validator.stats().corrupted, 1);
    }

    #[test]
    fn test_validator_truncated_record() {
        let mut validator = AofValidator::new();
        // Слишком короткая запись
        let record = vec![1, 0, 0, 0]; // op + частичный checksum
        let result = validator.validate_record(&record);

        assert_eq!(result, ValidationResult::Truncated);
        assert_eq!(validator.stats().truncated, 1);
    }

    #[test]
    fn test_validator_unknown_operation() {
        let mut validator = AofValidator::new();
        // Запись с неизвестной операцией
        let mut record = vec![99]; // Неизвестная операция

        record.extend_from_slice(&[0, 0, 0, 0]); // checksum
        record.extend_from_slice(&[0, 0, 0, 4]); // key_len
        record.extend_from_slice(b"test"); // key

        let result = validator.validate_record(&record);

        assert_eq!(result, ValidationResult::UnknownOperation(99));
        assert_eq!(validator.stats().unknown_op, 1);
    }

    #[test]
    fn test_integrity_stats() {
        let mut stats = IntegrityStats::default();

        stats.update(&ValidationResult::Valid);
        stats.update(&ValidationResult::Valid);
        stats.update(&ValidationResult::Corrupted {
            expected: 1,
            actual: 2,
        });

        assert_eq!(stats.checked, 3);
        assert_eq!(stats.valid, 2);
        assert_eq!(stats.corrupted, 1);

        // сравнение с допуском
        let rate = stats.success_rate();

        assert!((rate - 66.666_666_666_666_67).abs() < 1e-9, "rate = {rate}");
        // corruption 33% > 5% -> критическая проблема
        assert!(stats.has_critical_issues());
    }

    #[test]
    fn test_critical_issues_detection() {
        let mut stats = IntegrityStats::default();

        // 10% corruption - критично
        for _ in 0..9 {
            stats.update(&ValidationResult::Valid);
        }

        stats.update(&ValidationResult::Corrupted {
            expected: 1,
            actual: 2,
        });

        assert!(stats.has_critical_issues());
    }
}
