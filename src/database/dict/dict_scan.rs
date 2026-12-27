//! Stateless cursor scan (Redis `dictScan`).

use crate::Dict;

/// Increments the reversed cursor over the bits covered by `mask`.
#[inline]
const fn next_cursor(
    cursor: usize,
    mask: usize,
) -> usize {
    // Set the unmasked bits so that the carry propagates through them.
    let v = cursor | !mask;

    v.reverse_bits().wrapping_add(1).reverse_bits()
}

impl<K, V, T> Dict<K, V, T> {
    /// Visits the entries of one cursor position and returns the next cursor;
    /// `0` means the scan is complete. Start with cursor `0`.
    ///
    /// Reads only: it neither rehashes nor allocates.
    pub fn scan<F>(
        &self,
        cursor: u64,
        mut f: F,
    ) -> u64
    where
        F: FnMut(&K, &V),
    {
        if self.is_empty() {
            return 0;
        }

        let mut v = cursor as usize;

        if self.rehashidx == -1 {
            let table = &self.tables[0];

            table.visit_bucket(v & table.mask, &mut f);

            v = next_cursor(v, table.mask);
        } else {
            let (small, big) = if self.tables[0].capacity > self.tables[1].capacity {
                (&self.tables[1], &self.tables[0])
            } else {
                (&self.tables[0], &self.tables[1])
            };
            let (m0, m1) = (small.mask, big.mask);

            small.visit_bucket(v & m0, &mut f);

            // Visit every bucket of the bigger table that the smaller table's
            // bucket expands into.
            loop {
                big.visit_bucket(v & m1, &mut f);

                v = next_cursor(v, m1);

                if v & (m0 ^ m1) == 0 {
                    break;
                }
            }
        }

        v as u64
    }
}
