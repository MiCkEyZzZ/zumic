use std::sync::{Arc, LazyLock};

use dashmap::DashMap;

/// Пул для повторного использования `Arc<str>` для одинаковых
/// имён каналов.
///
/// Видимость: внутри текущего крейта (crate-private), недоступен
/// снаружи.
static CHANNEL_INTERN: LazyLock<DashMap<String, Arc<str>>> = LazyLock::new(DashMap::new);

/// Возвращает интернированный `Arc<str>` для заданного имени
/// канала.
/// При первом вызове с новым именем создаёт `Arc<str>` и сохраняет
/// его в пуле.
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
        // Первый вызов создаёт Arc<str> с ожидаемым текстом.
        let a1 = intern_channel("kin");

        assert_eq!(&*a1, "kin");

        // Второй вызов должен вернуть идентичный Arc (по указателю).
        let a2 = intern_channel("kin");

        assert!(Arc::ptr_eq(&a1, &a2), "Should return the same Arc instance");
    }

    #[test]
    fn test_intern_different_keys() {
        // Два разных имени → два разных Arc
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
        // Строка и литерал с одинаковым текстом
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
        // Все `"a"` должны ссылаться на один и тот же Arc.
        let a1 = arcs[0].clone();

        for arc in arcs.iter().filter(|arc| (*arc).as_ref() == "a") {
            assert!(
                Arc::ptr_eq(&a1, arc),
                "All interned Arcs for \"a\" should refer to the same instance"
            );
        }
    }
}
