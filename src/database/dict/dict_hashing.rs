//! Hashing strategies.

use std::hash::{BuildHasher, Hash, Hasher, RandomState};

use crate::database::dict_trait::DictType;

const MUL_A: u64 = 0x9E37_79B9_7F4A_7C15;
const MUL_B: u64 = 0xD6E8_FEB8_6659_FD93;

/// SipHash-1-3 with a random key per instance.
#[derive(Debug, Clone, Default)]
pub struct StandardDictType {
    pub(crate) state: RandomState,
}

/// The hasher behind [`FastDictType`].
#[derive(Debug, Clone)]
pub struct FastHasher {
    acc: u64,
    seed: u64,
}

/// Keyed multiply-fold hashing with a random seed per instance.
#[derive(Debug, Clone)]
pub struct FastDictType {
    seed_a: u64,
    seed_b: u64,
}

impl<Q: Hash + Eq + ?Sized> DictType<Q> for StandardDictType {
    #[inline]
    fn hash(
        &self,
        key: &Q,
    ) -> u64 {
        self.state.hash_one(key)
    }

    #[inline]
    fn equals(
        &self,
        key1: &Q,
        key2: &Q,
    ) -> bool {
        key1 == key2
    }
}

impl FastHasher {
    #[inline]
    const fn new(
        seed_a: u64,
        seed_b: u64,
    ) -> Self {
        Self {
            acc: seed_a,
            seed: seed_b,
        }
    }

    #[inline]
    const fn mix(
        &mut self,
        word: u64,
    ) {
        self.acc = fold_mul(self.acc ^ word, MUL_A);
    }
}

impl Hasher for FastHasher {
    #[inline]
    fn write(
        &mut self,
        bytes: &[u8],
    ) {
        let mut rest = bytes;

        while rest.len() >= 8 {
            let (head, tail) = rest.split_at(8);

            self.mix(u64::from_le_bytes(head.try_into().expect("8 bytes")));
            rest = tail;
        }

        if !rest.is_empty() {
            // Fewer than 8 bytes: the top byte is free, so it carries the length
            // and "a" differs from "a\0".
            let mut buf = [0u8; 8];

            buf[..rest.len()].copy_from_slice(rest);
            buf[7] = rest.len() as u8;

            self.mix(u64::from_le_bytes(buf));
        }
    }

    #[inline]
    fn write_u8(
        &mut self,
        i: u8,
    ) {
        self.mix(u64::from(i) | (1 << 56));
    }

    #[inline]
    fn write_u16(
        &mut self,
        i: u16,
    ) {
        self.mix(u64::from(i) | (2 << 56));
    }

    #[inline]
    fn write_u32(
        &mut self,
        i: u32,
    ) {
        self.mix(u64::from(i) | (4 << 56));
    }

    #[inline]
    fn write_u64(
        &mut self,
        i: u64,
    ) {
        self.mix(i);
    }

    #[inline]
    fn write_usize(
        &mut self,
        i: usize,
    ) {
        self.mix(i as u64);
    }

    #[inline]
    fn finish(&self) -> u64 {
        let h = fold_mul(self.acc ^ self.seed, MUL_B);

        h ^ (h >> 29)
    }
}

impl FastDictType {
    /// Creates an instance with fresh random seeds.
    #[must_use]
    pub fn new() -> Self {
        let state = RandomState::new();

        Self {
            seed_a: state.hash_one(0x5EED_0001_u64),
            seed_b: state.hash_one(0x5EED_0002_u64) | 1,
        }
    }

    /// Creates an instance with fixed seeds (reproducible tests, benchmarks).
    #[must_use]
    pub const fn with_seeds(
        seed_a: u64,
        seed_b: u64,
    ) -> Self {
        Self {
            seed_a,
            seed_b: seed_b | 1,
        }
    }
}

impl BuildHasher for FastDictType {
    type Hasher = FastHasher;

    /// Lets the same keyed hash drive `std::collections::HashMap` too.
    #[inline]
    fn build_hasher(&self) -> FastHasher {
        FastHasher::new(self.seed_a, self.seed_b)
    }
}

impl<Q: Hash + Eq + ?Sized> DictType<Q> for FastDictType {
    #[inline]
    fn hash(
        &self,
        key: &Q,
    ) -> u64 {
        let mut hasher = FastHasher::new(self.seed_a, self.seed_b);

        key.hash(&mut hasher);
        hasher.finish()
    }

    #[inline]
    fn equals(
        &self,
        key1: &Q,
        key2: &Q,
    ) -> bool {
        key1 == key2
    }
}

impl Default for FastDictType {
    fn default() -> Self {
        Self::new()
    }
}

/// Folded 64x64 -> 128 bit multiplication.
#[inline]
const fn fold_mul(
    a: u64,
    b: u64,
) -> u64 {
    let product = (a as u128).wrapping_mul(b as u128);

    (product as u64) ^ ((product >> 64) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pearson chi-square statistic of `keys` spread over `buckets` buckets.
    fn chi_square<I: Iterator<Item = u64>>(
        hashes: I,
        buckets: usize,
    ) -> (f64, usize) {
        let mut counts = vec![0usize; buckets];
        let mut total = 0usize;

        for h in hashes {
            counts[(h as usize) & (buckets - 1)] += 1;
            total += 1;
        }

        let expected = total as f64 / buckets as f64;
        let stat = counts
            .iter()
            .map(|&c| (c as f64 - expected).powi(2) / expected)
            .sum();

        (stat, buckets - 1)
    }

    /// Statistic must stay within ~6 standard deviations of its mean.
    fn assert_uniform(
        stat: f64,
        dof: usize,
    ) {
        let mean = dof as f64;
        let sd = (2.0 * mean).sqrt();

        assert!(
            (stat - mean).abs() < 6.0 * sd,
            "chi2 {stat} (dof {dof}) is not uniform"
        );
    }

    #[test]
    fn test_fast_hash_spreads_sequential_integers() {
        let ty = FastDictType::new();
        let (stat, dof) = chi_square((0..200_000u64).map(|k| ty.hash(&k)), 1024);

        assert_uniform(stat, dof);
    }

    #[test]
    fn test_fast_hash_spreads_strided_integers() {
        let ty = FastDictType::new();
        let (stat, dof) = chi_square((0..200_000u64).map(|k| ty.hash(&(k << 12))), 1024);

        assert_uniform(stat, dof);
    }

    #[test]
    fn test_fast_hash_spreads_similar_strings() {
        let ty = FastDictType::new();
        let (stat, dof) = chi_square(
            (0..200_000u32).map(|k| ty.hash(format!("user:{k}:session").as_str())),
            1024,
        );

        assert_uniform(stat, dof);
    }

    #[test]
    fn test_fast_hash_distinguishes_lengths_and_padding() {
        let ty = FastDictType::with_seeds(1, 2);

        assert_ne!(ty.hash(&b"a"[..]), ty.hash(&b"a\0"[..]));
        assert_ne!(ty.hash(&b""[..]), ty.hash(&b"\0"[..]));
        assert_ne!(ty.hash("ab"), ty.hash("a"));
    }

    #[test]
    fn test_instances_are_keyed_independently() {
        let a = FastDictType::new();
        let b = FastDictType::new();

        assert_ne!(a.hash(&42u64), b.hash(&42u64));

        let a = StandardDictType::default();
        let b = StandardDictType::default();

        assert_ne!(a.hash(&42u64), b.hash(&42u64));
    }

    #[test]
    fn test_borrowed_and_owned_forms_hash_alike() {
        let std_ty = StandardDictType::default();
        let fast_ty = FastDictType::new();
        let owned = String::from("hello");

        assert_eq!(std_ty.hash(&owned), std_ty.hash("hello"));
        assert_eq!(fast_ty.hash(&owned), fast_ty.hash("hello"));
    }
}
