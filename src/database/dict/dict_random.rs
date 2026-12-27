//! Random access: single random entry, fair random entry and sampling.

use std::hash::{BuildHasher, RandomState};

use crate::{database::dict_table::DictNode, Dict};

/// Entries gathered by [`Dict::fair_random_entry`] before one is picked.
const FAIR_SAMPLE: usize = 15;

/// Small xorshift64* generator.
#[derive(Debug, Clone)]
pub struct DictRng(u64);

impl DictRng {
    /// A generator with a fixed seed (reproducible).
    #[must_use]
    pub const fn with_seed(seed: u64) -> Self {
        // The state must never be zero.
        Self(if seed == 0 {
            0x9E37_79B9_7F4A_7C15
        } else {
            seed
        })
    }

    /// A generator seeded from the operating system via `RandomState`.
    #[must_use]
    pub fn from_entropy() -> Self {
        Self::with_seed(RandomState::new().hash_one(0xD1C7_u64))
    }

    /// The next 64 random bits.
    #[inline]
    pub const fn next_u64(&mut self) -> u64 {
        let mut x = self.0;

        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;

        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// Uniform value in `0..bound` (`bound > 0`), without modulo bias for
    /// practical bounds.
    #[inline]
    pub fn below(
        &mut self,
        bound: usize,
    ) -> usize {
        debug_assert!(bound > 0);

        ((u128::from(self.next_u64()) * bound as u128) >> 64) as usize
    }
}

impl Default for DictRng {
    fn default() -> Self {
        Self::from_entropy()
    }
}

fn chain_len<K, V>(mut node: Option<&DictNode<K, V>>) -> usize {
    let mut count = 0;

    while let Some(current) = node {
        count += 1;
        node = current.next.as_deref();
    }

    count
}

impl<K, V, T> Dict<K, V, T> {
    /// A random entry. Chosen bucket-first, so entries in short chains are a
    /// little more likely than entries in long ones; use
    /// [`fair_random_entry`](Self::fair_random_entry) when that matters.
    pub fn random_entry(
        &self,
        rng: &mut DictRng,
    ) -> Option<(&K, &V)> {
        if self.is_empty() {
            return None;
        }

        let head = if self.rehashidx == -1 {
            let old = &self.tables[0];

            loop {
                let slot = &old.table[rng.below(old.capacity)];

                if slot.is_some() {
                    break slot;
                }
            }
        } else {
            // Buckets of the old table below `rehashidx` are empty: draw from
            // the remaining old buckets and all new ones.
            let old = &self.tables[0];
            let new = &self.tables[1];
            let start = self.rehashidx.cast_unsigned();
            let span = old.capacity + new.capacity - start;

            loop {
                let h = start + rng.below(span);
                let slot = if h >= old.capacity {
                    &new.table[h - old.capacity]
                } else {
                    &old.table[h]
                };

                if slot.is_some() {
                    break slot;
                }
            }
        };

        let head = head.as_deref();
        let mut node = head?;

        for _ in 0..rng.below(chain_len(head)) {
            node = node.next.as_deref()?;
        }

        Some((&node.key, &node.value))
    }

    /// Up to `count` entries taken from consecutive buckets starting at a
    /// random place. Fast, but neighbours are correlated: it is a sample, not
    /// an independent draw.
    pub fn sample(
        &self,
        count: usize,
        rng: &mut DictRng,
    ) -> Vec<(&K, &V)> {
        let count = count.min(self.len());
        let mut out = Vec::with_capacity(count);

        if count == 0 {
            return out;
        }

        let rehashing = self.rehashidx != -1;
        let tables = if rehashing { 2 } else { 1 };
        let max_mask = if rehashing {
            self.tables[0].mask.max(self.tables[1].mask)
        } else {
            self.tables[0].mask
        };
        let mut index = (rng.next_u64() as usize) & max_mask;
        let mut empty_run = 0usize;
        let mut steps_left = count * 10;

        while out.len() < count && steps_left > 0 {
            steps_left -= 1;

            for table_index in 0..tables {
                // Everything below `rehashidx` in the old table is empty.
                if rehashing && table_index == 0 && index < self.rehashidx.cast_unsigned() {
                    if index >= self.tables[1].capacity {
                        index = self.rehashidx.cast_unsigned();
                    } else {
                        continue;
                    }
                }

                let table = &self.tables[table_index];

                if index >= table.capacity {
                    continue;
                }

                match table.table[index].as_deref() {
                    None => {
                        empty_run += 1;

                        if empty_run >= 5 && empty_run > count {
                            index = (rng.next_u64() as usize) & max_mask;
                            empty_run = 0;
                        }
                    }
                    Some(mut node) => {
                        empty_run = 0;

                        loop {
                            out.push((&node.key, &node.value));

                            if out.len() == count {
                                return out;
                            }

                            match node.next.as_deref() {
                                Some(next) => node = next,
                                None => break,
                            }
                        }
                    }
                }
            }

            index = (index + 1) & max_mask;
        }

        out
    }

    /// A random entry with every entry equally likely, regardless of chain
    /// length: draws a small sample and picks from it.
    pub fn fair_random_entry(
        &self,
        rng: &mut DictRng,
    ) -> Option<(&K, &V)> {
        let sample = self.sample(FAIR_SAMPLE, rng);

        if sample.is_empty() {
            return self.random_entry(rng);
        }

        Some(sample[rng.below(sample.len())])
    }
}
