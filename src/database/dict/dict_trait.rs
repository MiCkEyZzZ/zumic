//! Hashing and equality strategy of a [`Dict`](crate::dict::Dict).

/// Hash and equality functions used by a dictionary.
pub trait DictType<K: ?Sized> {
    /// Hashes `key`. Should be keyed with a per-process random seed when keys
    /// come fom untrusted clients (hash-flooding protection)
    fn hash(
        &self,
        key: &K,
    ) -> u64;

    /// Returns `true` when both keys are equal
    fn equals(
        &self,
        key1: &K,
        key2: &K,
    ) -> bool;
}
