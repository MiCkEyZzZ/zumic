//! Core [`HyperLogLog`] type and builder.
//!
//! Provides the precision-parameterized [`Hll`], its sparse/dense encoding
//! switch, cardinality estimation, merging, and precision helpers.

use serde::{Deserialize, Serialize};

use super::{HllHasher, MurmurHasher};
use crate::database::{HllDense, HllSparse};

/// Default HLL precision (P=14, 16K registers, ~0.81% error).
pub type HllDefault = Hll<14, MurmurHasher>;

/// Compact HLL configuration (P=4, 16 registers, ~26% error).
pub type HllCompact = Hll<4, MurmurHasher>;

/// High-precision HLL configuration (P=16, 65K registers, ~0.5% error).
pub type HllPrecise = Hll<16, MurmurHasher>;

/// Maximum-precision HLL configuration (P=18, 262K registers, ~0.4% error).
pub type HllMaxPrecision = Hll<18, MurmurHasher>;

/// Default HLL precision (14 bits = 16,384 registers).
///
/// Standard error: ~1.04/sqrt(2^14) ≈ 0.81%.
pub const DEFAULT_PRECISION: usize = 14;

/// Minimum allowed precision (4 bits = 16 registers).
///
/// Standard error: ~26%.
pub const MIN_PRECISION: usize = 4;

/// Maximum allowed precision (18 bits = 262,144 registers).
///
/// Standard error: ~0.4%.
pub const MAX_PRECISION: usize = 18;

/// Width of each register in bits (6 bits per register, storing the rho value).
const REGISTER_BITS: usize = 6;

/// Serialization format version kept for backward compatibility.
pub const SERIALIZATION_VERSION: u8 = 1;

/// Internal trait used to validate precision at compile time.
trait ValidatePrecision {
    /// Compile-time assertion that the precision is within the allowed range.
    const IS_VALID: ();
}

/// Represents a [`HyperLogLog`] in either dense or sparse form.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum HllEncoding<const P: usize> {
    /// Sparse representation for small sets.
    Sparse(HllSparse<P>),

    /// Dense representation for large sets.
    Dense(Box<HllDense<P>>),
}

/// [`HyperLogLog`]: a structure for approximate cardinality estimation with
/// configurable precision.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Hll<const P: usize = DEFAULT_PRECISION, H: HllHasher = MurmurHasher> {
    /// Current sparse or dense encoding.
    pub encoding: HllEncoding<P>,

    /// Serialization format version.
    pub version: u8,

    /// Hasher used to map values to registers.
    // NOTE: the hasher is not serialized. After deserialization, `H::default()`
    // is used instead.
    #[serde(skip, default)]
    pub hasher: H,
}

/// Usage statistics for monitoring an HLL.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HllStats {
    /// Estimated cardinality.
    pub cardinality: f64,

    /// Approximate memory usage in bytes.
    pub memory_bytes: usize,

    /// Whether the HLL currently uses the sparse encoding.
    pub is_sparse: bool,

    /// Number of non-zero registers.
    pub non_zero_registers: usize,

    /// Precision in bits.
    pub precision: usize,

    /// Standard error for the configured precision.
    pub standard_error: f64,

    /// Name of the hasher in use.
    pub hasher_name: &'static str,

    /// Serialization format version.
    pub version: u8,
}

/// Builder for creating an [`Hll`] with custom parameters.
pub struct HllBuilder<const P: usize = DEFAULT_PRECISION, H: HllHasher = MurmurHasher> {
    /// Optional sparse-to-dense conversion threshold.
    threshold: Option<usize>,

    /// Hasher to use for the built HLL.
    hasher: H,
}

impl<const P: usize, H: HllHasher> Hll<P, H> {
    /// Creates a new empty HLL with the configured precision.
    #[must_use]
    pub fn new() -> Self {
        let _: () = Self::IS_VALID;

        Self {
            encoding: HllEncoding::Sparse(HllSparse::new()),
            version: SERIALIZATION_VERSION,
            hasher: H::default(),
        }
    }

    /// Creates an HLL with the given hasher.
    pub const fn with_hasher(hasher: H) -> Self {
        let _: () = Self::IS_VALID;

        Self {
            encoding: HllEncoding::Sparse(HllSparse::new()),
            version: SERIALIZATION_VERSION,
            hasher,
        }
    }

    /// Creates an HLL with the given sparse-to-dense conversion threshold.
    #[must_use]
    pub fn with_threshold(threshold: usize) -> Self {
        let _: () = Self::IS_VALID;

        Self {
            encoding: HllEncoding::Sparse(HllSparse::with_threshold(threshold)),
            version: SERIALIZATION_VERSION,
            hasher: H::default(),
        }
    }

    #[allow(clippy::unused_self)]
    /// Returns the HLL precision (number of bits in the register index).
    #[inline]
    pub const fn precision(&self) -> usize {
        P
    }

    #[allow(clippy::unused_self)]
    /// Returns the number of registers.
    #[inline]
    pub const fn num_registers(&self) -> usize {
        num_registers(P)
    }

    #[allow(clippy::unused_self)]
    /// Returns the size of the dense representation in bytes.
    #[inline]
    pub const fn dense_size(&self) -> usize {
        dense_size(P)
    }

    #[allow(clippy::unused_self)]
    /// Returns the standard error for the current precision.
    #[inline]
    pub fn standard_error(&self) -> f64 {
        standard_error(P)
    }

    /// Returns the name of the hasher in use.
    #[inline]
    pub fn hasher_name(&self) -> &'static str {
        self.hasher.name()
    }

    /// Adds `value` to the HLL.
    pub fn add(
        &mut self,
        value: &[u8],
    ) {
        let hash = self.hasher.hash_bytes(value);
        let (index, rho) = Self::index_and_rho(hash);

        match &mut self.encoding {
            HllEncoding::Sparse(sparse) => {
                let current = sparse.get_register(index);
                if rho > current {
                    sparse.set_register(index, rho);

                    // Проверяем, нужно ли переключиться на dense
                    if sparse.should_convert_to_dense() {
                        self.convert_to_dense();
                    }
                }
            }
            HllEncoding::Dense(dense) => {
                let current = dense.get_register(index);
                if rho > current {
                    dense.set_register(index, rho);
                }
            }
        }
    }

    /// Estimates the cardinality of the set (number of unique elements).
    pub fn estimate_cardinality(&self) -> f64 {
        let mut sum = 0.0;
        let mut zeros = 0;

        match &self.encoding {
            HllEncoding::Sparse(sparse) => {
                // Для sparse: итерируем только ненулевые регистры
                for (_index, val) in sparse.iter() {
                    sum += 1.0 / (1_u64 << val) as f64;
                }

                // Добавляем вклад нулевых регистров
                zeros = sparse.count_zeros(self.num_registers());

                sum += zeros as f64; // 2^0 = 1
            }
            HllEncoding::Dense(dense) => {
                // Для dense: итерируем все регистры
                for i in 0..self.num_registers() {
                    let val = dense.get_register(i);

                    if val == 0 {
                        zeros += 1;
                    }

                    sum += 1.0 / (1_u64 << val) as f64;
                }
            }
        }

        let m = self.num_registers() as f64;
        let alpha = alpha_constant(P);
        let raw_estimate = alpha * m * m / sum;

        // Коррекция для малых множеств
        if raw_estimate <= 2.5 * m && zeros != 0 {
            m * (m / zeros as f64).ln()
        } else {
            raw_estimate
        }
    }

    /// Merges another HLL into this one.
    // **IMPORTANT**: both HLLs must use the same hasher type `H`.
    // The type system enforces this via `merge(&mut self, other: &Hll<P, H>)`.
    pub fn merge(
        &mut self,
        other: &Hll<P, H>,
    ) {
        let num_registers = self.num_registers();

        match (&mut self.encoding, &other.encoding) {
            (HllEncoding::Sparse(sparse1), HllEncoding::Sparse(sparse2)) => {
                sparse1.merge(sparse2);
                if sparse1.should_convert_to_dense() {
                    self.convert_to_dense();
                }
            }
            (HllEncoding::Sparse(_), HllEncoding::Dense(_)) => {
                self.convert_to_dense();
                self.merge(other);
            }
            (HllEncoding::Dense(dense1), HllEncoding::Sparse(sparse2)) => {
                for (index, value) in sparse2.iter() {
                    let current = dense1.get_register(index);
                    if value > current {
                        dense1.set_register(index, value);
                    }
                }
            }
            (HllEncoding::Dense(dense1), HllEncoding::Dense(dense2)) => {
                for i in 0..num_registers {
                    let val1 = dense1.get_register(i);
                    let val2 = dense2.get_register(i);
                    if val2 > val1 {
                        dense1.set_register(i, val2);
                    }
                }
            }
        }
    }

    /// Returns usage statistics for the HLL.
    pub fn stats(&self) -> HllStats {
        match &self.encoding {
            HllEncoding::Sparse(sparse) => {
                let heap = sparse.memory_footprint();
                HllStats {
                    cardinality: self.estimate_cardinality(),
                    memory_bytes: std::mem::size_of::<Hll<P, H>>().saturating_add(heap),
                    is_sparse: true,
                    non_zero_registers: sparse.len(),
                    precision: P,
                    standard_error: self.standard_error(),
                    hasher_name: self.hasher_name(),
                    version: self.version,
                }
            }
            HllEncoding::Dense(dense) => {
                let mut non_zero = 0;
                for i in 0..self.num_registers() {
                    if dense.get_register(i) != 0 {
                        non_zero += 1;
                    }
                }

                let heap = dense.memory_footprint();
                HllStats {
                    cardinality: self.estimate_cardinality(),
                    memory_bytes: std::mem::size_of::<Hll<P, H>>().saturating_add(heap),
                    is_sparse: false,
                    non_zero_registers: non_zero,
                    precision: P,
                    standard_error: self.standard_error(),
                    hasher_name: self.hasher_name(),
                    version: self.version,
                }
            }
        }
    }

    /// Converts the HLL to the dense representation if it is currently sparse.
    pub fn convert_to_dense(&mut self) {
        if let HllEncoding::Sparse(sparse) = &self.encoding {
            let dense = HllDense::from_sparse(sparse);

            self.encoding = HllEncoding::Dense(Box::new(dense));
        }
    }

    /// Checks whether the HLL uses the sparse representation.
    #[inline]
    pub const fn is_sparse(&self) -> bool {
        matches!(self.encoding, HllEncoding::Sparse(_))
    }

    /// Splits a 64-bit hash into a register index and a rho value.
    fn index_and_rho(hash: u64) -> (usize, u8) {
        // Старшие Р бит индекс регистра
        let index = (hash >> (64 - P)) as usize;
        // Оставшиеся (64 - Р) бит
        let w = hash << P;
        // rho = число ведущих нулей + 1
        // но НЕ больше (64 - Р + 1)
        let rho = ((w.leading_zeros() + 1).min((64 - P) as u32 + 1)) as u8;

        (index, rho)
    }

    // NOTE: методы `get_register` и `set_register` в данный момент не используются.
    // Они сохранены как внутренние всп. ф-ии для возможной унификации логики
    // доступа к Sparse/Dense в будущем.

    /// Reads the 6-bit register at `index`.
    #[allow(dead_code)]
    fn get_register(
        &self,
        index: usize,
    ) -> u8 {
        match &self.encoding {
            HllEncoding::Sparse(sparse) => sparse.get_register(index),
            HllEncoding::Dense(dense) => dense.get_register(index),
        }
    }

    /// Writes the 6-bit `value` into register `index`.
    #[allow(dead_code)]
    fn set_register(
        &mut self,
        index: usize,
        value: u8,
    ) {
        match &mut self.encoding {
            HllEncoding::Sparse(sparse) => {
                sparse.set_register(index, value);

                if sparse.should_convert_to_dense() {
                    self.convert_to_dense();
                }
            }
            HllEncoding::Dense(dense) => {
                dense.set_register(index, value);
            }
        }
    }
}

impl<const P: usize, H: HllHasher> HllBuilder<P, H> {
    /// Creates a new builder.
    #[must_use]
    pub fn new() -> Self {
        Self {
            threshold: None,
            hasher: H::default(),
        }
    }

    /// Creates a builder with the given hasher.
    pub const fn with_hasher(hasher: H) -> Self {
        Self {
            threshold: None,
            hasher,
        }
    }

    /// Sets the sparse-to-dense conversion threshold.
    #[must_use]
    pub const fn threshold(
        mut self,
        threshold: usize,
    ) -> Self {
        self.threshold = Some(threshold);
        self
    }

    /// Builds the HLL using the configured parameters.
    pub fn build(self) -> Hll<P, H> {
        match self.threshold {
            Some(t) => Hll {
                encoding: HllEncoding::Sparse(HllSparse::with_threshold(t)),
                version: SERIALIZATION_VERSION,
                hasher: self.hasher,
            },
            None => Hll {
                encoding: HllEncoding::Sparse(HllSparse::new()),
                version: SERIALIZATION_VERSION,
                hasher: self.hasher,
            },
        }
    }
}

impl<const P: usize, H: HllHasher> ValidatePrecision for Hll<P, H> {
    const IS_VALID: () = assert!(
        P >= MIN_PRECISION && P <= MAX_PRECISION,
        "HLL precision must be in range [4..18]"
    );
}

impl<const P: usize, H: HllHasher> Default for Hll<P, H> {
    /// Creates a new empty HLL by default.
    fn default() -> Self {
        Self::new()
    }
}

impl<const P: usize, H: HllHasher> Default for HllBuilder<P, H> {
    /// Creates a new builder by default.
    fn default() -> Self {
        Self::new()
    }
}

/// Computes the number of registers for the given precision.
#[must_use]
#[inline]
pub const fn num_registers(precision: usize) -> usize {
    1 << precision
}

/// Computes the size of the dense array in bytes for the given precision.
#[must_use]
#[inline]
pub const fn dense_size(precision: usize) -> usize {
    num_registers(precision) * REGISTER_BITS / 8
}

/// Computes the standard error for the given precision.
///
/// Formula: σ = 1.04 / sqrt(m), where m = 2^precision.
#[must_use]
pub fn standard_error(precision: usize) -> f64 {
    1.04 / (num_registers(precision) as f64).sqrt()
}

/// Computes the alpha constant for the given precision.
#[must_use]
pub fn alpha_constant(precision: usize) -> f64 {
    let m = num_registers(precision) as f64;

    if precision >= 7 {
        0.7213 / (1.0 + 1.079 / m) // m >= 128
    } else if precision == 4 {
        0.673
    } else if precision == 5 {
        0.697
    } else {
        0.709 // precision == 6
    }
}

/// Chooses the optimal precision based on the expected cardinality and target
/// error.
#[must_use]
pub fn choose_precision(
    _expected_cardinality: u64,
    target_error: f64,
) -> usize {
    let required_registers = (1.04 / target_error).powi(2);

    if required_registers.is_nan() {
        return MIN_PRECISION;
    }

    (MIN_PRECISION..=MAX_PRECISION)
        .find(|&precision| {
            let exponent = i32::try_from(precision).unwrap_or(i32::MAX);
            required_registers <= 2.0_f64.powi(exponent)
        })
        .unwrap_or(MAX_PRECISION)
}

/// Computes the recommended sparse threshold for the given precision.
#[must_use]
pub fn recommended_threshold(precision: usize) -> usize {
    let num_regs = num_registers(precision);

    (num_regs / 4).min(3000)
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::{SipHasher, XxHasher};

    type H = HllDefault;

    #[test]
    fn test_new_hll_is_sparse() {
        let hll = H::new();

        assert!(hll.is_sparse());

        let stats = hll.stats();

        assert!(stats.is_sparse);
        assert_eq!(stats.non_zero_registers, 0);
        assert!(stats.memory_bytes < 1000); // Должно быть намного меньше 12KB
        assert_eq!(stats.hasher_name, "MurmurHash");
    }

    #[test]
    fn test_different_hashers() {
        let mut hll_murmur = Hll::<14, MurmurHasher>::new();
        let mut hll_xxhash = Hll::<14, XxHasher>::new();
        let mut hll_siphash = Hll::<14, SipHasher>::new();

        // Добавляем одинаковые данные
        for i in 0..1000 {
            let data = format!("item_{i}");

            hll_murmur.add(data.as_bytes());
            hll_xxhash.add(data.as_bytes());
            hll_siphash.add(data.as_bytes());
        }

        // Все должны давать близкие оценки
        let est_murmur = hll_murmur.estimate_cardinality();
        let est_xxhash = hll_xxhash.estimate_cardinality();
        let est_siphash = hll_siphash.estimate_cardinality();

        assert!((est_murmur - 1000.0).abs() < 100.0);
        assert!((est_xxhash - 1000.0).abs() < 100.0);
        assert!((est_siphash - 1000.0).abs() < 100.0);
        assert_eq!(hll_murmur.hasher_name(), "MurmurHash");
        assert_eq!(hll_xxhash.hasher_name(), "XxHasher");
        assert_eq!(hll_siphash.hasher_name(), "SipHash");
    }

    #[test]
    fn test_builder_with_hasher() {
        let xxhasher = XxHasher::default();
        let hll = HllBuilder::<14, XxHasher>::with_hasher(xxhasher)
            .threshold(5000)
            .build();

        assert_eq!(hll.hasher_name(), "XxHasher");
        assert!(hll.is_sparse());
    }

    #[test]
    fn test_precision_constants() {
        assert_eq!(num_registers(4), 16);
        assert_eq!(num_registers(14), 16_384);
        assert_eq!(num_registers(18), 262_144);
        assert_eq!(dense_size(4), 12); // 16 * 6 / 8 = 12 байтов
        assert_eq!(dense_size(14), 12_288); // 16384 * 6 / 8 = 12288 байтов
        assert_eq!(dense_size(18), 196_608); // 262144 * 6 / 8 = 196608 байтов
    }

    #[test]
    fn test_standard_error_calculation() {
        let err4 = standard_error(4);
        let err14 = standard_error(14);
        let err18 = standard_error(18);

        assert!((err4 - 0.26).abs() < 0.01);
        assert!((err14 - 0.00812).abs() < 0.0001);
        assert!((err18 - 0.00203).abs() < 0.0001);
    }

    #[test]
    fn test_different_precisions() {
        let n = 200_000;
        let expected = f64::from(n);

        let mut hll4 = Hll::<4>::new();
        let mut hll14 = Hll::<14>::new();
        let mut hll18 = Hll::<18>::new();

        // Add the same elements to all HyperLogLog instances.
        for i in 0..n {
            let elem = format!("item_{i}");

            hll4.add(elem.as_bytes());
            hll14.add(elem.as_bytes());
            hll18.add(elem.as_bytes());
        }

        let error4 = (hll4.estimate_cardinality() - expected).abs() / expected;
        let error14 = (hll14.estimate_cardinality() - expected).abs() / expected;
        let error18 = (hll18.estimate_cardinality() - expected).abs() / expected;

        assert!(error18 < error14);
        assert!(error14 < error4);
    }

    #[test]
    fn test_precision_error_bounds() {
        assert!(standard_error(18) < standard_error(14));
        assert!(standard_error(14) < standard_error(4));
    }

    #[test]
    fn test_type_aliases() {
        let _compact: HllCompact = Hll::<4>::new();
        let _default: HllDefault = Hll::<14>::new();
        let _precise: HllPrecise = Hll::<16>::new();
        let _max: HllMaxPrecision = Hll::<18>::new();
    }

    #[test]
    fn test_builder_pattern() {
        let hll1 = HllBuilder::<14>::new().build();
        let hll2 = HllBuilder::<14>::new().threshold(5000).build();

        assert!(hll1.is_sparse());
        assert!(hll2.is_sparse());
    }

    #[test]
    fn test_stats_include_precision() {
        let mut hll = Hll::<14>::new();

        for i in 0..100 {
            hll.add(format!("item_{i}").as_bytes());
        }

        let stats = hll.stats();

        assert_eq!(stats.precision, 14);
        assert!((stats.standard_error - 0.00812).abs() < 0.0001);
    }

    #[test]
    fn test_memory_scaling_with_precision() {
        let hll4 = Hll::<4>::new();
        let hll14 = Hll::<14>::new();
        let hll18 = Hll::<18>::new();

        // Плотные размеры должны масштабироваться экспоненциально
        assert_eq!(hll4.dense_size(), 12); // 6 байт разреженный
        assert_eq!(hll14.dense_size(), 12_288); // 12 КБ
        assert_eq!(hll18.dense_size(), 196_608); // 196 КБ
    }

    #[test]
    fn test_add_elements_sparse() {
        let mut hll = H::new();

        // Добавляем несколько элементов
        for i in 0..100 {
            hll.add(format!("element_{i}").as_bytes());
        }

        // Должно остаться sparse
        assert!(hll.is_sparse());

        let cardinality = hll.estimate_cardinality();

        assert!(cardinality > 50.0 && cardinality < 150.0); // Примерная оценка
    }

    #[test]
    fn test_auto_conversion_to_dense() {
        let mut hll = H::with_threshold(100);

        for i in 0..1000 {
            hll.add(format!("element_{i}").as_bytes());
        }

        assert!(!hll.is_sparse());

        let stats = hll.stats();

        assert!(!stats.is_sparse);

        let min_expected = std::mem::size_of::<Hll<14, MurmurHasher>>() + hll.dense_size();

        assert!(
            stats.memory_bytes >= min_expected,
            "memory_bytes={}, min_expected={}",
            stats.memory_bytes,
            min_expected
        );
    }

    #[test]
    fn test_cardinality_estimation() {
        let mut hll = H::new();
        // Add a known number of unique elements.
        let num_elements = 10_000;
        let expected = f64::from(num_elements);

        for i in 0..num_elements {
            hll.add(format!("unique_{i}").as_bytes());
        }

        let estimate = hll.estimate_cardinality();
        let error = (estimate - expected).abs() / expected;

        // The standard HLL error is approximately 1.04 / sqrt(m), or 0.81% for m =
        // 16384. Verify that the estimation error remains within 5%.
        assert!(
            error < 0.05,
            "Error: {:.2}%, estimate: {}",
            error * 100.0,
            estimate
        );
    }

    #[test]
    fn test_merge_sparse_sparse() {
        let mut hll1 = H::new();
        let mut hll2 = H::new();

        // Добавляем разные элементы
        for i in 0..50 {
            hll1.add(format!("a_{i}").as_bytes());
        }

        for i in 0..50 {
            hll2.add(format!("b_{i}").as_bytes());
        }

        let card1 = hll1.estimate_cardinality();
        let card2 = hll2.estimate_cardinality();

        hll1.merge(&hll2);

        let card_merged = hll1.estimate_cardinality();

        // Объединённая кардинальность должна быть примерно равна сумме
        assert!(card_merged > card1 && card_merged > card2);
        assert!((card_merged - (card1 + card2)).abs() < 20.0);
    }

    #[test]
    fn test_merge_sparse_dense() {
        let mut sparse = H::with_threshold(50);
        let mut dense = H::with_threshold(10);

        // sparse остаётся sparse
        for i in 0..30 {
            sparse.add(format!("sparse_{i}").as_bytes());
        }

        // dense становится dense
        for i in 0..100 {
            dense.add(format!("dense_{i}").as_bytes());
        }

        assert!(sparse.is_sparse());
        assert!(!dense.is_sparse());

        sparse.merge(&dense);

        // После merge должно стать dense
        assert!(!sparse.is_sparse());
    }

    #[test]
    fn test_duplicate_elements() {
        let mut hll = H::new();

        // Добавляем одинаковые элементы
        for _ in 0..1000 {
            hll.add(b"same_element");
        }

        let estimate = hll.estimate_cardinality();

        // Должна оценить ~1 уникальный элемент
        assert!(estimate < 5.0);
    }

    #[test]
    fn test_stats() {
        let mut hll = H::new();

        for i in 0..100 {
            hll.add(format!("item_{i}").as_bytes());
        }

        let stats = hll.stats();

        assert!(stats.cardinality > 50.0 && stats.cardinality < 150.0);
        assert!(stats.is_sparse);
        assert!(stats.non_zero_registers > 0);
        assert_eq!(stats.version, SERIALIZATION_VERSION);
        assert!(stats.memory_bytes < hll.dense_size());
    }

    #[test]
    fn test_serialization_sparse() {
        let mut hll = H::new();

        for i in 0..100 {
            hll.add(format!("test_{i}").as_bytes());
        }

        let serialized = bincode::serialize(&hll).unwrap();
        let deserialized: H = bincode::deserialize(&serialized).unwrap();

        assert_eq!(hll, deserialized);
        assert!(deserialized.is_sparse());
    }

    #[test]
    fn test_serialization_dense() {
        let mut hll = H::with_threshold(10);

        for i in 0..1000 {
            hll.add(format!("test_{i}").as_bytes());
        }

        assert!(!hll.is_sparse());

        let serialized = bincode::serialize(&hll).unwrap();
        let deserialized: H = bincode::deserialize(&serialized).unwrap();

        assert_eq!(hll, deserialized);
        assert!(!deserialized.is_sparse());
    }

    #[test]
    fn test_memory_efficiency() {
        let mut sparse = H::new();
        let mut dense = H::with_threshold(10);

        // Добавляем одинаковое количество элементов
        for i in 0..50 {
            sparse.add(format!("elem_{i}").as_bytes());
            dense.add(format!("elem_{i}").as_bytes());
        }

        // собираем статистику
        let sparse_stats = sparse.stats();
        let dense_stats = dense.stats();

        // проверки
        assert!(sparse_stats.is_sparse, "expected sparse to remain sparse");
        assert!(!dense_stats.is_sparse, "expected dense to be dense");
        assert!(
            sparse_stats.memory_bytes < dense_stats.memory_bytes,
            "Expected sparse ({}) < dense ({}). If you want a stronger guarantee \
            (e.g. 10x), increase the number of unique elements inserted in the test \
            or optimize sparse.memory_footprint().",
            sparse_stats.memory_bytes,
            dense_stats.memory_bytes
        );
    }

    #[test]
    fn test_memory_monotonic_growth() {
        let mut hll = Hll::<14>::with_threshold(50);
        let mut last_mem = hll.stats().memory_bytes;

        for i in 0..200 {
            hll.add(format!("elem_{i}").as_bytes());

            let mem = hll.stats().memory_bytes;

            assert!(mem >= last_mem);

            last_mem = mem;
        }
    }

    #[test]
    fn test_merge_idempotent() {
        let mut hll = Hll::<14>::new();

        for i in 0..1000 {
            hll.add(format!("x_{i}").as_bytes());
        }

        let before = hll.clone();

        hll.merge(&before);

        assert_eq!(hll, before);
    }

    #[test]
    fn test_clone_preserves_memory_footprint() {
        let mut hll = Hll::<14>::with_threshold(50);

        for i in 0..500 {
            hll.add(format!("e_{i}").as_bytes());
        }

        let clone = hll.clone();

        assert_eq!(hll.stats().memory_bytes, clone.stats().memory_bytes);
    }

    #[test]
    fn test_merge_with_same_hasher() {
        let mut hll1 = Hll::<14, MurmurHasher>::new();
        let mut hll2 = Hll::<14, MurmurHasher>::new();

        for i in 0..50 {
            hll1.add(format!("a_{i}").as_bytes());
        }

        for i in 0..50 {
            hll2.add(format!("b_{i}").as_bytes());
        }

        let card1 = hll1.estimate_cardinality();
        let card2 = hll2.estimate_cardinality();

        hll1.merge(&hll2);

        let card_merged = hll1.estimate_cardinality();

        assert!(card_merged > card1 && card_merged > card2);
        assert!((card_merged - (card1 + card2)).abs() < 20.0);
    }

    #[test]
    fn test_stats_includes_hasher_name() {
        let hll = Hll::<14, XxHasher>::new();
        let stats = hll.stats();

        assert_eq!(stats.hasher_name, "XxHasher");
        assert_eq!(stats.precision, 14);
    }

    #[test]
    fn test_serialization_preserves_functionality() {
        let mut hll = H::new();

        for i in 0..100 {
            hll.add(format!("test_{i}").as_bytes());
        }

        let serialized = bincode::serialize(&hll).unwrap();
        let mut deserialized: H = bincode::deserialize(&serialized).unwrap();

        // После десериализации хешер восстанавливается через Default
        assert_eq!(deserialized.hasher_name(), "MurmurHash");

        // Можем продолжать добавлять элементы
        deserialized.add(b"new_item");

        assert!(deserialized.estimate_cardinality() > 100.0);
    }
}
