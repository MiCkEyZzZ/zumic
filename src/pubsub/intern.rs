//! Channel-name interning shared across pub/sub components.

use std::sync::{Arc, LazyLock};

use dashmap::DashMap;

/// Pool that reuses `Arc<str>` values for identical channel names.
///
/// Crate-private and not exposed outside the crate.
static CHANNEL_INTERN: LazyLock<DashMap<String, Arc<str>>> = LazyLock::new(DashMap::new);

/// Returns an interned `Arc<str>` for the given channel name.
///
/// The first call with a new name creates the `Arc<str>` and stores it in the
/// pool.
#[inline]
pub(crate) fn intern_channel<S: AsRef<str>>(chan: S) -> Arc<str> {
    let key = chan.as_ref();
    let entry = CHANNEL_INTERN
        .entry(key.to_string())
        .or_insert_with(|| Arc::from(key.to_string()));
    entry.clone()
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_intern_new_and_repeats() {
        // The first call creates an `Arc<str>` with the expected text.
        let a1 = intern_channel("kin");

        assert_eq!(&*a1, "kin");

        // The second call must return the same `Arc` (by pointer).
        let a2 = intern_channel("kin");

        assert!(Arc::ptr_eq(&a1, &a2), "Should return the same Arc instance");
    }

    #[test]
    fn test_intern_different_keys() {
        // Two different names yield two different `Arc`s.
        let a1 = intern_channel("dzadza");
        let a2 = intern_channel("maz");

        assert_eq!(&*a1, "dzadza");
        assert_eq!(&*a2, "maz");
        assert!(
            !Arc::ptr_eq(&a1, &a2),
            "Different keys should yield different Arcs"
        );
    }

    #[test]
    fn test_intern_mixed_static_and_string() {
        // A `String` and a literal with the same text.
        let s = String::from("hello");
        let a1 = intern_channel(&s as &str);
        let a2 = intern_channel("hello");

        assert!(Arc::ptr_eq(&a1, &a2), "Arc instances should be identical");
    }

    #[test]
    fn test_intern_concurrent() {
        let keys = ["a", "b", "a", "c", "b", "a"];
        let handles: Vec<_> = keys
            .iter()
            .map(|&k| std::thread::spawn(move || intern_channel(k)))
            .collect();
        let arcs: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        // All `"a"` values must refer to the same `Arc`.
        let a1 = arcs[0].clone();

        for arc in arcs.iter().filter(|arc| (*arc).as_ref() == "a") {
            assert!(
                Arc::ptr_eq(&a1, arc),
                "All interned Arcs for \"a\" should refer to the same instance"
            );
        }
    }
}
