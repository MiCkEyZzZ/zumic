//! Трансформация и манипуляция для [`Sds`].

use crate::{database::sds_search::find_bytes, Sds};

/// Блок нулей, которым `set_range` дополняет строку до `offset`.
static ZEROS: [u8; 4096] = [0; 4096];

impl Sds {
    /// Возвращает копию строки с ASCII-буквами в верхнем регистре.
    #[must_use]
    pub fn to_uppercase(&self) -> Sds {
        let mut out = self.clone();

        out.make_uppercase();

        out
    }

    /// Возвращает копию строки с ASCII-буквами в нижнем регистре.
    #[must_use]
    pub fn to_lowercase(&self) -> Sds {
        let mut out = self.clone();

        out.make_lowercase();

        out
    }

    /// Переводит ASCII-буквы в верхний регистр на месте, без аллокаций.
    #[inline]
    pub fn make_uppercase(&mut self) {
        self.as_mut_slice().make_ascii_uppercase();
    }

    /// Переводит ASCII-буквы в нижний регистр на месте, без аллокаций.
    #[inline]
    pub fn make_lowercase(&mut self) {
        self.as_mut_slice().make_ascii_lowercase();
    }

    /// Возвращает копию без пробельных символов с обоих концов.
    #[must_use]
    pub fn trim(&self) -> Sds {
        Sds::from_bytes(trim_end_bytes(trim_start_bytes(self.as_slice())))
    }

    /// Возвращает копию без ведущих пробельных символов.
    #[must_use]
    pub fn trim_start(&self) -> Sds {
        Sds::from_bytes(trim_start_bytes(self.as_slice()))
    }

    /// Возвращает копию без замыкающих пробельных символов.
    #[must_use]
    pub fn trim_end(&self) -> Sds {
        Sds::from_bytes(trim_end_bytes(self.as_slice()))
    }

    /// Заменяет все непересекающиеся вхождения `from` на `to`.
    ///
    /// Вхождения ищутся слева направо, как у `str::replace`: `"aaa"` с заменой
    /// `"aa"` на `"b"` даёт `"ba"`. Пустой `to` удаляет вхождения.
    ///
    /// Пустой `from` ничего не находит, и возвращается копия исходной строки
    /// (`str::replace` в этом случае вставил бы `to` между всеми символами).
    ///
    /// Результат собирается по заранее вычисленной длине: одна аллокация, а
    /// если результат помещается в inline — ни одной.
    ///
    /// # Panics
    ///
    /// Паникует, если длина результата не помещается в `usize`.
    #[must_use]
    pub fn replace(
        &self,
        from: &[u8],
        to: &[u8],
    ) -> Sds {
        let haystack = self.as_slice();

        // Нет вхождений (или пустой `from`) - результат равен исходной строке.
        if from.is_empty() || find_bytes(haystack, from).is_none() {
            return self.clone();
        }

        // Первый проход: только длина. Тот же `replace_segments`, что и при
        // сборке, поэтому длина и содержимое не могут разойтись.
        let mut new_len = 0usize;

        replace_segments(haystack, from, to, |chunk| {
            new_len = new_len
                .checked_add(chunk.len())
                .expect("Sds::replace: result length overflows usize");
        });

        if new_len <= Self::INLINE_CAP {
            // Результат помещается в inline: собираем на стеке, без кучи
            let mut buf = [0u8; Self::INLINE_CAP];
            let mut n = 0;

            replace_segments(haystack, from, to, |chunk| {
                buf[n..n + chunk.len()].copy_from_slice(chunk);

                n += chunk.len();
            });

            Sds::from_bytes(&buf[..n])
        } else {
            // Одна аллокация ровно под результат, `from_vec` забирает её без
            // копирования.
            let mut out = Vec::with_capacity(new_len);

            replace_segments(haystack, from, to, |chunk| out.extend_from_slice(chunk));

            Sds::from_vec(out)
        }
    }

    /// Записывает `value` начиная с позиции `offset`.
    ///
    /// # Panics
    ///
    /// Паникует, если `offset + value.len()` не помещается в `usize`.
    pub fn set_range(
        &mut self,
        offset: usize,
        value: &[u8],
    ) {
        if value.is_empty() {
            return;
        }

        let end = offset
            .checked_add(value.len())
            .expect("Sds::set_range: offset + value.len() overflow usize");
        let old_len = self.len();

        if offset < old_len {
            // Начало записи внутри строки: перезаписываем пересечение...
            let overlap = value.len().min(old_len - offset);

            self.as_mut_slice()[offset..offset + overlap].copy_from_slice(&value[..overlap]);

            // ...а то, что вышло за прежний конец, дописываем
            if overlap < value.len() {
                self.append(&value[overlap..]);
            }
        } else {
            // Запись целиком за концом: нули в разрыве, затем `value`.
            // Резервируем всё сразу - не больше одной алолокации.
            self.reserve(end - old_len);

            let mut gap = offset - old_len;

            while gap > 0 {
                let n = gap.min(ZEROS.len());

                self.append(&ZEROS[..n]);

                gap -= n;
            }

            self.append(value);
        }
    }

    /// Возвращает копию диапазона `[start, end]`.
    #[must_use]
    pub fn get_range(
        &self,
        start: isize,
        end: isize,
    ) -> Sds {
        match range_bounds(self.len(), start, end) {
            Some((from, to)) => Sds::from_bytes(&self.as_slice()[from..to]),
            None => Sds::default(),
        }
    }
}

// Стандарт C (C99 п.7.4.1.3) определяет isspace так: возвращает истину для
// пробела, горизонтальной табуляции, перевода строки, вертикальной табуляции,
// перевода страницы и возврата каретки. В локали "C" (и "POSIX") это ровно
// шесть перечисленных символов.

/// Пробельный символ в смысле `isspace` из С-локали.
#[inline]
const fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | 0x0B | 0x0C | b'\r')
}

/// Срез без ведущих пробельных символов.
#[inline]
fn trim_start_bytes(bytes: &[u8]) -> &[u8] {
    let start = bytes
        .iter()
        .position(|&b| !is_space(b))
        .unwrap_or(bytes.len());

    &bytes[start..]
}

/// Срез без замыкающих пробельных символов.
#[inline]
fn trim_end_bytes(bytes: &[u8]) -> &[u8] {
    let end = bytes
        .iter()
        .rposition(|&b| !is_space(b))
        .map_or(0, |i| i + 1);

    &bytes[..end]
}

/// Переводит Redis-диапазон `[start, end]` в полуинтервал `(from, to)` внутри
/// `0..len`.
fn range_bounds(
    len: usize,
    start: isize,
    end: isize,
) -> Option<(usize, usize)> {
    if len == 0 {
        return None;
    }

    // Длина любой аллокации не превышает `isize::MAX`, приведение безопасно.
    let len_i = isize::try_from(len).unwrap();
    // `len_i + negative` не переполняется: сумма не меньше `isize::MIN`.
    let from = if start < 0 { len_i + start } else { start };
    let to = if end < 0 { len_i + end } else { end };

    // Прижимаем границы к строке. Прижатие никогда не лечит перевёрнутый
    // диапазон (`from` только растёт, `to` только убывает), поэтому `from > to`
    // после него означает пустой диапазон: перевёрнутый изначально либо целиком
    // лежащий вне строки - левее или правее.
    let from = from.max(0);
    let to = to.min(len_i - 1);

    if from > to {
        return None;
    }

    Some((
        usize::try_from(from).unwrap(),
        usize::try_from(to).unwrap() + 1,
    ))
}

/// Возвращает `sink` фрагменты результата замены по порядку: кусок исходной
/// строки, `to`, кусок `to`, ..., остаток.
///
/// `from` не должен быть пустым.
fn replace_segments<F: FnMut(&[u8])>(
    haystack: &[u8],
    from: &[u8],
    to: &[u8],
    mut sink: F,
) {
    debug_assert_ne!(from, &[] as &[u8]);

    let mut rest = haystack;

    while let Some(pos) = find_bytes(rest, from) {
        sink(&rest[..pos]);
        sink(to);

        rest = &rest[pos + from.len()..];
    }

    sink(rest);
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use super::*;

    fn sds(s: &str) -> Sds {
        Sds::from_str(s)
    }

    fn filled(
        byte: u8,
        n: usize,
    ) -> Sds {
        Sds::from_bytes(vec![byte; n])
    }

    fn text(bytes: &[u8]) -> &str {
        std::str::from_utf8(bytes).expect("тест использует только ASCII")
    }

    /// Все строки над `alphabet` длиной `0..=max_len`.
    fn all_strings(
        alphabet: &[u8],
        max_len: usize,
    ) -> Vec<Vec<u8>> {
        let mut all = vec![Vec::new()];
        let mut layer = vec![Vec::new()];

        for _ in 0..max_len {
            let mut next = Vec::with_capacity(layer.len() * alphabet.len());

            for prefix in &layer {
                for &c in alphabet {
                    let mut s = prefix.clone();
                    s.push(c);
                    next.push(s);
                }
            }

            all.extend(next.iter().cloned());

            layer = next;
        }

        all
    }

    /// Детерминированный ГПСЧ (xorshift64*), чтобы не тянуть `rand`.
    struct XorShift(u64);

    impl XorShift {
        fn next_u64(&mut self) -> u64 {
            let mut x = self.0;

            x ^= x >> 12;
            x ^= x << 25;
            x ^= x >> 27;

            self.0 = x;

            x.wrapping_mul(0x2545_F491_4F6C_DD1D)
        }

        fn below(
            &mut self,
            n: usize,
        ) -> usize {
            (self.next_u64() % n as u64) as usize
        }
    }

    /// Результат должен быть в каноническом представлении: inline тогда и
    /// только тогда, когда помещается.
    fn assert_canonical(s: &Sds) {
        s.debug_assert_invariants();
        assert_eq!(
            s.is_inline(),
            s.len() <= Sds::INLINE_CAP,
            "неканоническое представление при len = {}",
            s.len()
        );
    }

    #[test]
    fn test_to_uppercase_and_lowercase_ascii() {
        let s = sds("Hello World 123 !?");

        assert_eq!(s.to_uppercase().as_slice(), b"HELLO WORLD 123 !?");
        assert_eq!(s.to_lowercase().as_slice(), b"hello world 123 !?");
    }

    #[test]
    fn test_case_conversion_does_not_modify_original() {
        let s = sds("MiXeD");
        let _ = s.to_uppercase();
        let _ = s.to_lowercase();

        assert_eq!(s.as_slice(), b"MiXeD");
    }

    #[test]
    fn test_case_conversion_leaves_non_ascii_untouched() {
        let s = sds("Привет abc ÄÖ");
        let up = s.to_uppercase();

        assert_eq!(up.as_str().unwrap(), "Привет ABC ÄÖ");

        let low = s.to_lowercase();

        assert_eq!(low.as_str().unwrap(), "Привет abc ÄÖ");
    }

    #[test]
    fn test_case_conversion_empty_string() {
        let s = Sds::default();

        assert!(s.to_uppercase().is_empty());
        assert!(s.to_lowercase().is_empty());
    }

    #[test]
    fn test_case_conversion_all_256_bytes_match_std() {
        for b in 0..=255u8 {
            let s = Sds::from_bytes([b]);

            assert_eq!(s.to_uppercase().as_slice(), &[b.to_ascii_uppercase()][..]);
            assert_eq!(s.to_lowercase().as_slice(), &[b.to_ascii_lowercase()][..]);
        }
    }

    #[test]
    fn test_case_conversion_is_idempotent() {
        let s = sds("Some Text 42");

        assert_eq!(s.to_uppercase().to_uppercase(), s.to_uppercase());
        assert_eq!(s.to_lowercase().to_lowercase(), s.to_lowercase());
        assert_eq!(s.to_uppercase().to_lowercase(), s.to_lowercase());
    }

    #[test]
    fn test_make_case_works_in_place_for_inline_and_heap() {
        for mut s in [sds("abc"), filled(b'a', Sds::INLINE_CAP + 20)] {
            let was_inline = s.is_inline();
            let ptr = s.as_slice().as_ptr();

            s.make_uppercase();

            assert!(s.as_slice().iter().all(|b| !b.is_ascii_lowercase()));
            assert_eq!(s.as_slice().as_ptr(), ptr, "make_uppercase не на месте");

            s.make_lowercase();

            assert!(s.as_slice().iter().all(|b| !b.is_ascii_uppercase()));
            assert_eq!(s.as_slice().as_ptr(), ptr, "make_lowercase не на месте");
            assert_eq!(s.is_inline(), was_inline);

            s.debug_assert_invariants();
        }
    }

    #[test]
    fn test_case_conversion_keeps_representation() {
        let heap = filled(b'q', Sds::INLINE_CAP + 1);

        assert!(!heap.to_uppercase().is_inline());
        assert!(sds("q").to_uppercase().is_inline());
        assert_eq!(heap.to_uppercase().len(), heap.len());
    }

    #[test]
    fn test_case_conversion_binary_data_only_touches_letters() {
        let s = Sds::from_bytes([0x00u8, b'a', 0xFF, b'Z', 0x80]);

        assert_eq!(
            s.to_uppercase().as_slice(),
            &[0x00u8, b'A', 0xFF, b'Z', 0x80][..]
        );
        assert_eq!(
            s.to_lowercase().as_slice(),
            &[0x00u8, b'a', 0xFF, b'z', 0x80][..]
        );
    }

    #[test]
    fn test_trim_removes_all_six_whitespace_bytes() {
        let s = Sds::from_bytes(b" \t\n\x0B\x0C\rXY \t\n\x0B\x0C\r");

        assert_eq!(s.trim().as_slice(), b"XY");
        assert_eq!(s.trim_start().as_slice(), b"XY \t\n\x0B\x0C\r");
        assert_eq!(s.trim_end().as_slice(), b" \t\n\x0B\x0C\rXY");
    }

    #[test]
    fn test_trim_keeps_inner_whitespace() {
        assert_eq!(sds("  a  b  ").trim().as_slice(), b"a  b");
    }

    #[test]
    fn test_trim_only_one_side() {
        assert_eq!(sds("  hi").trim().as_slice(), b"hi");
        assert_eq!(sds("hi  ").trim().as_slice(), b"hi");
        assert_eq!(sds("  hi").trim_end().as_slice(), b"  hi");
        assert_eq!(sds("hi  ").trim_start().as_slice(), b"hi  ");
    }

    #[test]
    fn test_trim_no_whitespace_returns_equal_string() {
        let s = sds("nospace");

        assert_eq!(s.trim(), s);
        assert_eq!(s.trim_start(), s);
        assert_eq!(s.trim_end(), s);
    }

    #[test]
    fn test_trim_all_whitespace_gives_empty() {
        let s = sds(" \t\r\n ");

        assert!(s.trim().is_empty());
        assert!(s.trim_start().is_empty());
        assert!(s.trim_end().is_empty());
    }

    #[test]
    fn test_trim_empty_string() {
        let s = Sds::default();

        assert!(s.trim().is_empty());
        assert!(s.trim_start().is_empty());
        assert!(s.trim_end().is_empty());
    }

    #[test]
    fn test_trim_does_not_touch_non_ascii_or_nul() {
        // U+00A0 (неразрывный пробел) в UTF-8 — байты C2 A0.
        let nbsp = Sds::from_bytes(b"\xC2\xA0x\xC2\xA0");

        assert_eq!(nbsp.trim().as_slice(), b"\xC2\xA0x\xC2\xA0");

        // NUL — не пробельный символ.
        let nul = Sds::from_bytes(b"\0 a \0");

        assert_eq!(nul.trim().as_slice(), b"\0 a \0");
    }

    #[test]
    fn test_trim_heap_string_shrinks_to_inline() {
        let mut data = vec![b' '; 40];

        data.extend_from_slice(b"core");
        data.extend_from_slice(&[b'\t'; 40]);
        let s = Sds::from_bytes(&data);

        assert!(!s.is_inline());

        let t = s.trim();

        assert_eq!(t.as_slice(), b"core");

        assert_canonical(&t);
    }

    #[test]
    fn test_trim_composes_from_start_and_end() {
        for data in all_strings(&[b'a', b' ', b'\t', 0x0B], 5) {
            let s = Sds::from_bytes(&data);

            assert_eq!(s.trim(), s.trim_start().trim_end());
            assert_eq!(s.trim(), s.trim_end().trim_start());
            assert_eq!(s.trim().trim(), s.trim(), "trim идемпотентен");
        }
    }

    #[test]
    fn test_trim_matches_std_exhaustive() {
        let alphabet = [b'a', b' ', b'\t', b'\n', 0x0B, 0x0C, b'\r'];
        let is_ws = |c: char| matches!(c, ' ' | '\t' | '\n' | '\x0B' | '\x0C' | '\r');

        for data in all_strings(&alphabet, 5) {
            let s = Sds::from_bytes(&data);
            let st = text(&data);

            assert_eq!(s.trim().as_slice(), st.trim_matches(is_ws).as_bytes());
            assert_eq!(
                s.trim_start().as_slice(),
                st.trim_start_matches(is_ws).as_bytes()
            );
            assert_eq!(
                s.trim_end().as_slice(),
                st.trim_end_matches(is_ws).as_bytes()
            );
        }
    }

    #[test]
    fn test_replace_basic() {
        assert_eq!(sds("a-b-c").replace(b"-", b"::").as_slice(), b"a::b::c");
        assert_eq!(
            sds("hello world").replace(b"o", b"0").as_slice(),
            b"hell0 w0rld"
        );
    }

    #[test]
    fn test_replace_without_match_returns_equal_string() {
        let s = sds("abc");

        assert_eq!(s.replace(b"x", b"y"), s);
        assert_eq!(s.replace(b"abcd", b"y"), s, "from длиннее строки");
    }

    #[test]
    fn test_replace_with_empty_to_deletes_occurrences() {
        assert_eq!(sds("a-b-c").replace(b"-", b"").as_slice(), b"abc");
        assert_eq!(sds("xxabxx").replace(b"x", b"").as_slice(), b"ab");
    }

    #[test]
    fn test_replace_whole_string() {
        assert_eq!(sds("abc").replace(b"abc", b"xyz").as_slice(), b"xyz");
        assert!(sds("abc").replace(b"abc", b"").is_empty());
    }

    #[test]
    fn test_replace_at_start_and_end() {
        assert_eq!(sds("abcabc").replace(b"abc", b"X").as_slice(), b"XX");
        assert_eq!(sds("abcxabc").replace(b"abc", b"X").as_slice(), b"XxX");
    }

    #[test]
    fn test_replace_occurrences_do_not_overlap() {
        assert_eq!(sds("aaa").replace(b"aa", b"b").as_slice(), b"ba");
        assert_eq!(sds("aaaa").replace(b"aa", b"b").as_slice(), b"bb");
    }

    #[test]
    fn test_replace_does_not_rescan_replacement() {
        // Результат замены не участвует в дальнейшем поиске.
        assert_eq!(sds("aa").replace(b"a", b"aa").as_slice(), b"aaaa");
    }

    #[test]
    fn test_replace_empty_from_is_noop() {
        assert_eq!(sds("abc").replace(b"", b"-").as_slice(), b"abc");
        assert!(Sds::default().replace(b"", b"-").is_empty());
        assert!(Sds::default().replace(b"x", b"y").is_empty());
    }

    #[test]
    fn test_replace_does_not_modify_original() {
        let s = sds("a-b");
        let _ = s.replace(b"-", b"+++");

        assert_eq!(s.as_slice(), b"a-b");
    }

    #[test]
    fn test_replace_binary_data() {
        let s = Sds::from_bytes([1u8, 0, 2, 0, 3]);

        assert_eq!(
            s.replace(&[0], &[9, 9]).as_slice(),
            &[1u8, 9, 9, 2, 9, 9, 3][..]
        );
    }

    #[test]
    fn test_replace_growth_crosses_inline_boundary() {
        // 20 байт -> 40 байт: inline превращается в heap.
        let s = filled(b'a', 20);

        assert!(s.is_inline());

        let r = s.replace(b"a", b"bb");

        assert_eq!(r.len(), 40);
        assert!(r.as_slice().iter().all(|&b| b == b'b'));

        assert_canonical(&r);
    }

    #[test]
    fn test_replace_shrinking_crosses_into_inline() {
        // 60 байт -> 20 байт: heap превращается в inline.
        let s = filled(b'a', 60);

        assert!(!s.is_inline());

        let r = s.replace(b"aaa", b"b");

        assert_eq!(r.len(), 20);

        assert_canonical(&r);
    }

    #[test]
    fn test_replace_result_is_canonical_around_inline_cap() {
        for n in Sds::INLINE_CAP.saturating_sub(3)..=Sds::INLINE_CAP + 3 {
            let s = filled(b'a', n);
            // Результат ровно длиной `n` из слов "b" + "a"*(n-1).
            let r = s.replace(b"a", b"b");

            assert_eq!(r.len(), n);

            assert_canonical(&r);
        }
    }

    #[test]
    fn test_replace_to_longer_than_from_many_times() {
        let s = filled(b'a', 100);
        let r = s.replace(b"a", b"abc");

        assert_eq!(r.len(), 300);
        assert!(r.as_slice().chunks(3).all(|c| c == b"abc"));

        assert_canonical(&r);
    }

    #[test]
    fn test_replace_matches_std_exhaustive() {
        let haystacks = all_strings(b"ab", 8);
        let froms: Vec<Vec<u8>> = all_strings(b"ab", 3)
            .into_iter()
            .filter(|f| !f.is_empty())
            .collect();
        let tos: [&[u8]; 5] = [b"", b"x", b"xy", b"a", b"abab"];

        for h in &haystacks {
            let s = Sds::from_bytes(h);

            for from in &froms {
                for to in tos {
                    let expected = text(h).replace(text(from), text(to));
                    let got = s.replace(from, to);

                    assert_eq!(
                        got.as_slice(),
                        expected.as_bytes(),
                        "replace({:?}, {:?}) in {:?}",
                        text(from),
                        text(to),
                        text(h)
                    );

                    assert_canonical(&got);
                }
            }
        }
    }

    #[test]
    fn test_get_range_redis_documentation_examples() {
        let s = sds("This is a string");

        assert_eq!(s.get_range(0, 3).as_slice(), b"This");
        assert_eq!(s.get_range(-3, -1).as_slice(), b"ing");
        assert_eq!(s.get_range(0, -1).as_slice(), b"This is a string");
        assert_eq!(s.get_range(10, 100).as_slice(), b"string");
    }

    #[test]
    fn test_get_range_redis_test_suite_cases() {
        let s = sds("Hello World");

        assert_eq!(s.get_range(0, 3).as_slice(), b"Hell");
        assert_eq!(s.get_range(0, -1).as_slice(), b"Hello World");
        assert_eq!(s.get_range(-4, -1).as_slice(), b"orld");
        assert_eq!(s.get_range(5, 3).as_slice(), b"");
        assert_eq!(s.get_range(5, 5000).as_slice(), b" World");
        assert_eq!(s.get_range(-5000, 10000).as_slice(), b"Hello World");
    }

    #[test]
    fn test_get_range_is_inclusive_on_both_ends() {
        let s = sds("abcdef");

        assert_eq!(s.get_range(2, 2).as_slice(), b"c");
        assert_eq!(s.get_range(0, 0).as_slice(), b"a");
        assert_eq!(s.get_range(5, 5).as_slice(), b"f");
        assert_eq!(s.get_range(1, 3).as_slice(), b"bcd");
    }

    #[test]
    fn test_get_range_negative_start_only() {
        let s = sds("abcdef");

        assert_eq!(s.get_range(-2, 5).as_slice(), b"ef");
        assert_eq!(s.get_range(-6, 2).as_slice(), b"abc");
        assert_eq!(s.get_range(-1, 100).as_slice(), b"f");
    }

    #[test]
    fn test_get_range_negative_end_only() {
        let s = sds("abcdef");

        assert_eq!(s.get_range(0, -2).as_slice(), b"abcde");
        assert_eq!(s.get_range(1, -1).as_slice(), b"bcdef");
        assert_eq!(s.get_range(2, -4).as_slice(), b"c");
    }

    #[test]
    fn test_get_range_both_negative() {
        let s = sds("abcdef");

        assert_eq!(s.get_range(-3, -1).as_slice(), b"def");
        assert_eq!(s.get_range(-4, -4).as_slice(), b"c");
        assert_eq!(s.get_range(-1, -3).as_slice(), b"", "start правее end");
    }

    #[test]
    fn test_get_range_start_greater_than_end_is_empty() {
        let s = sds("abcdef");

        assert!(s.get_range(4, 2).is_empty());
        assert!(s.get_range(5, 0).is_empty());
        assert!(s.get_range(-1, 0).is_empty());
    }

    #[test]
    fn test_get_range_clamps_out_of_bounds() {
        let s = sds("abc");

        assert_eq!(s.get_range(0, 100).as_slice(), b"abc");
        assert_eq!(s.get_range(-100, 100).as_slice(), b"abc");
        assert_eq!(s.get_range(-100, 1).as_slice(), b"ab");
        assert_eq!(s.get_range(1, 100).as_slice(), b"bc");
    }

    #[test]
    fn test_get_range_entirely_outside_is_empty() {
        let s = sds("abc");

        // Правее строки.
        assert!(s.get_range(3, 10).is_empty());
        assert!(s.get_range(100, 200).is_empty());
        // Левее строки (в части версий Redis тут возвращается первый байт).
        assert!(s.get_range(-100, -100).is_empty());
        assert!(s.get_range(-100, -50).is_empty());
        assert!(s.get_range(0, -100).is_empty());
        assert!(s.get_range(-100, -4).is_empty());
    }

    #[test]
    fn test_get_range_boundaries_exactly_at_edges() {
        let s = sds("abc");

        assert_eq!(s.get_range(0, 2).as_slice(), b"abc");
        assert_eq!(
            s.get_range(0, 3).as_slice(),
            b"abc",
            "end == len прижимается"
        );
        assert!(
            s.get_range(3, 3).is_empty(),
            "start == len — уже за строкой"
        );
        assert_eq!(s.get_range(-3, -1).as_slice(), b"abc");
        assert_eq!(s.get_range(-4, -1).as_slice(), b"abc", "start == -len - 1");
        assert!(s.get_range(-4, -4).is_empty());
    }

    #[test]
    fn test_get_range_on_empty_string_is_always_empty() {
        let s = Sds::default();

        for (a, b) in [(0, 0), (0, -1), (-1, 0), (-5, 5), (isize::MIN, isize::MAX)] {
            assert!(s.get_range(a, b).is_empty());
        }
    }

    #[test]
    fn test_get_range_isize_extremes_do_not_overflow() {
        let s = sds("abc");

        assert_eq!(s.get_range(isize::MIN, isize::MAX).as_slice(), b"abc");
        assert_eq!(s.get_range(0, isize::MAX).as_slice(), b"abc");
        assert!(s.get_range(isize::MAX, isize::MAX).is_empty());
        assert!(s.get_range(isize::MIN, isize::MIN).is_empty());
        assert!(s.get_range(0, isize::MIN).is_empty());
        assert!(s.get_range(isize::MAX, isize::MIN).is_empty());
        assert_eq!(s.get_range(isize::MIN, -1).as_slice(), b"abc");
    }

    #[test]
    fn test_get_range_result_representation() {
        let s = filled(b'x', Sds::INLINE_CAP + 10);
        let short = s.get_range(0, 4);
        let long = s.get_range(0, -1);

        assert_canonical(&short);
        assert_canonical(&long);

        assert!(short.is_inline());
        assert!(!long.is_inline());
        assert_eq!(long.len(), s.len());
    }

    #[test]
    fn test_get_range_does_not_modify_original() {
        let s = sds("abcdef");
        let _ = s.get_range(1, 3);

        assert_eq!(s.as_slice(), b"abcdef");
    }

    #[test]
    fn get_range_matches_reference_model_exhaustive() {
        fn model(
            data: &[u8],
            start: isize,
            end: isize,
        ) -> Vec<u8> {
            let len = i128::try_from(data.len()).unwrap();

            let normalize = |bound: isize| {
                let bound = i128::try_from(bound).unwrap();

                if bound < 0 {
                    len + bound
                } else {
                    bound
                }
            };

            let start = normalize(start).max(0);
            let end = normalize(end).min(len - 1);

            if start > end {
                return Vec::new();
            }

            data[usize::try_from(start).unwrap()..=usize::try_from(end).unwrap()].to_vec()
        }

        for len in 0..=6usize {
            let data: Vec<u8> = (0..len).map(|i| b'a' + i as u8).collect();
            let s = Sds::from_bytes(&data);

            for start in -9..=9isize {
                for end in -9..=9isize {
                    assert_eq!(
                        s.get_range(start, end).as_slice(),
                        model(&data, start, end).as_slice(),
                        "len = {len}, start = {start}, end = {end}"
                    );
                }
            }
        }
    }

    #[test]
    fn test_get_range_matches_wide_model_on_extreme_indexes() {
        // Reference model uses i128 to avoid arithmetic overflow.
        fn model(
            data: &[u8],
            start: isize,
            end: isize,
        ) -> Vec<u8> {
            let len = i128::try_from(data.len()).unwrap();

            let norm = |index: isize| {
                let index = i128::try_from(index).unwrap();

                if index < 0 {
                    len + index
                } else {
                    index
                }
            };

            let (start, end) = (norm(start), norm(end));

            (0..len)
                .filter(|&index| start <= index && index <= end)
                .map(|index| data[usize::try_from(index).unwrap()])
                .collect()
        }

        let data = b"abcdefg";
        let s = Sds::from_bytes(data);
        let len = isize::try_from(data.len()).unwrap();

        let probes = [
            isize::MIN,
            isize::MIN + 1,
            -len - 1,
            -len,
            -1,
            0,
            1,
            len - 1,
            len,
            len + 1,
            isize::MAX - 1,
            isize::MAX,
        ];

        for &start in &probes {
            for &end in &probes {
                assert_eq!(
                    s.get_range(start, end).as_slice(),
                    model(data, start, end).as_slice(),
                    "start = {start}, end = {end}"
                );
            }
        }
    }

    #[test]
    fn test_set_range_redis_documentation_examples() {
        let mut s = sds("Hello World");

        s.set_range(6, b"Redis");

        assert_eq!(s.as_slice(), b"Hello Redis");

        // Несуществующий ключ: строка создаётся с нулевым дополнением.
        let mut fresh = Sds::default();

        fresh.set_range(6, b"Redis");
        assert_eq!(fresh.as_slice(), b"\0\0\0\0\0\0Redis");
    }

    #[test]
    fn test_set_range_overwrites_inside_without_growth() {
        let mut s = sds("abcdef");

        s.set_range(2, b"XY");

        assert_eq!(s.as_slice(), b"abXYef");
        assert_eq!(s.len(), 6);

        s.debug_assert_invariants();
    }

    #[test]
    fn test_set_range_at_start() {
        let mut s = sds("abcdef");

        s.set_range(0, b"XYZ");

        assert_eq!(s.as_slice(), b"XYZdef");
    }

    #[test]
    fn test_set_range_exactly_up_to_the_end() {
        let mut s = sds("abcdef");

        s.set_range(4, b"XY");

        assert_eq!(s.as_slice(), b"abcdXY");
        assert_eq!(s.len(), 6);
    }

    #[test]
    fn test_set_range_overlapping_the_end_extends() {
        let mut s = sds("abcdef");

        s.set_range(4, b"XYZW");

        assert_eq!(s.as_slice(), b"abcdXYZW");

        s.debug_assert_invariants();
    }

    #[test]
    fn test_set_range_at_len_acts_like_append() {
        let mut s = sds("abc");

        s.set_range(3, b"def");

        assert_eq!(s.as_slice(), b"abcdef");
    }

    #[test]
    fn test_set_range_beyond_end_pads_with_zeros() {
        let mut s = sds("ab");

        s.set_range(5, b"XY");

        assert_eq!(s.as_slice(), b"ab\0\0\0XY");

        s.debug_assert_invariants();
    }

    #[test]
    fn test_set_range_on_empty_string() {
        let mut s = Sds::default();

        s.set_range(0, b"abc");

        assert_eq!(s.as_slice(), b"abc");

        let mut s = Sds::default();

        s.set_range(2, b"a");

        assert_eq!(s.as_slice(), b"\0\0a");
    }

    #[test]
    fn test_set_range_padding_larger_than_one_zero_block() {
        // Разрыв больше `ZEROS.len()` — несколько проходов цикла.
        let gap = ZEROS.len() * 2 + 123;
        let mut s = Sds::default();

        s.set_range(gap, b"x");

        assert_eq!(s.len(), gap + 1);
        assert!(s.as_slice()[..gap].iter().all(|&b| b == 0));
        assert_eq!(s.as_slice()[gap], b'x');

        s.debug_assert_invariants();
    }

    #[test]
    fn test_set_range_empty_value_is_noop() {
        let mut s = sds("abc");

        s.set_range(1, b"");

        assert_eq!(s.as_slice(), b"abc");

        let mut e = Sds::default();

        e.set_range(0, b"");

        assert!(e.is_empty());
    }

    #[test]
    fn test_set_range_empty_value_with_huge_offset_neither_grows_nor_panics() {
        let mut s = sds("abc");

        s.set_range(usize::MAX, b"");
        s.set_range(1 << 40, b"");

        assert_eq!(s.as_slice(), b"abc");
        assert!(s.is_inline());
    }

    #[test]
    #[should_panic(expected = "offset + value.len() overflow usize")]
    fn test_set_range_offset_plus_len_overflow_panics() {
        let mut s = sds("abc");

        s.set_range(usize::MAX, b"x");
    }

    #[test]
    fn test_set_range_promotes_inline_to_heap() {
        let mut s = sds("abc");

        assert!(s.is_inline());

        s.set_range(Sds::INLINE_CAP, b"tail");

        assert!(!s.is_inline());
        assert_eq!(s.len(), Sds::INLINE_CAP + 4);
        assert_eq!(&s.as_slice()[..3], b"abc");
        assert!(s.as_slice()[3..Sds::INLINE_CAP].iter().all(|&b| b == 0));
        assert_eq!(&s.as_slice()[Sds::INLINE_CAP..], b"tail");

        s.debug_assert_invariants();
    }

    #[test]
    fn test_set_range_on_heap_string_in_place() {
        let mut s = filled(b'a', Sds::INLINE_CAP + 20);
        let ptr = s.as_slice().as_ptr();

        s.set_range(5, b"XYZ");

        assert_eq!(&s.as_slice()[5..8], b"XYZ");
        assert_eq!(s.len(), Sds::INLINE_CAP + 20);
        assert_eq!(
            s.as_slice().as_ptr(),
            ptr,
            "запись внутри строки не должна переаллоцировать"
        );
    }

    #[test]
    fn test_set_range_preserves_bytes_around_the_write() {
        let mut s = sds("0123456789");

        s.set_range(3, b"ab");

        assert_eq!(s.as_slice(), b"012ab56789");
    }

    #[test]
    fn test_set_range_then_get_range_roundtrip() {
        let mut s = Sds::default();

        s.set_range(10, b"value");

        assert_eq!(s.get_range(10, -1).as_slice(), b"value");
        assert_eq!(s.get_range(0, 9).as_slice(), &[0u8; 10][..]);
    }

    #[test]
    fn test_set_range_matches_vec_model_on_random_operations() {
        let mut rng = XorShift(0xD1B5_4A32_D192_ED03);

        for _ in 0..200 {
            let mut s = Sds::default();
            let mut model: Vec<u8> = Vec::new();

            for _ in 0..40 {
                let offset = rng.below(60);
                let v_len = rng.below(12);
                let value: Vec<u8> = (0..v_len).map(|_| b'a' + rng.below(26) as u8).collect();

                s.set_range(offset, &value);

                if !value.is_empty() {
                    let end = offset + value.len();

                    if end > model.len() {
                        model.resize(end, 0);
                    }

                    model[offset..end].copy_from_slice(&value);
                }

                assert_eq!(
                    s.as_slice(),
                    model.as_slice(),
                    "offset = {offset}, value = {value:?}"
                );
                s.debug_assert_invariants();
            }
        }
    }

    #[test]
    fn test_case_conversion_parity_in_place_and_copy_inline_and_heap() {
        let inputs = [
            Sds::from_bytes(b"MiXeD Case 123"),
            Sds::from_bytes(b""),
            Sds::from_bytes([0x00u8, b'a', 0xFF, b'Z', b'\0', b'm']),
            filled(b'a', Sds::INLINE_CAP - 1),
            filled(b'Z', Sds::INLINE_CAP),
            filled(b'm', Sds::INLINE_CAP + 16),
        ];

        for s in inputs {
            let up_copy = s.to_uppercase();
            let mut up_in_place = s.clone();

            up_in_place.make_uppercase();

            assert_eq!(up_in_place, up_copy);
            assert_eq!(up_in_place.len(), s.len());

            assert_canonical(&up_in_place);
            assert_canonical(&up_copy);

            let low_copy = s.to_lowercase();
            let mut low_in_place = s.clone();

            low_in_place.make_lowercase();

            assert_eq!(low_in_place, low_copy);
            assert_eq!(low_in_place.len(), s.len());

            assert_canonical(&low_in_place);
            assert_canonical(&low_copy);
        }
    }

    #[test]
    fn test_embedded_nul_is_binary_safe() {
        let s = Sds::from_bytes([b'A', 0x00, b'b', b'C', 0x00]);

        assert_eq!(s.to_uppercase().as_slice(), &[b'A', 0x00, b'B', b'C', 0x00]);

        let mut in_place = s.clone();

        in_place.make_lowercase();

        assert_eq!(in_place.as_slice(), &[b'a', 0x00, b'b', b'c', 0x00]);
        assert_eq!(sds(" \0a\0 ").trim().as_slice(), b"\0a\0");
        assert_eq!(
            Sds::from_bytes([b'a', 0x00, b'a'])
                .replace(b"a", b"BB")
                .as_slice(),
            &[b'B', b'B', 0x00, b'B', b'B']
        );

        let ranged = Sds::from_bytes([b'x', 0x00, b'y', b'z']);

        assert_eq!(ranged.get_range(1, 2).as_slice(), &[0x00, b'y']);

        let mut with_gap = Sds::from_bytes([b'A', 0x00, b'B']);

        with_gap.set_range(1, &[0xFF, 0x00]);

        assert_eq!(with_gap.as_slice(), &[b'A', 0xFF, 0x00]);
    }

    #[test]
    fn test_get_range_single_byte_and_full_range() {
        let one = sds("X");

        assert_eq!(one.get_range(0, 0).as_slice(), b"X");
        assert_eq!(one.get_range(-1, -1).as_slice(), b"X");
        assert_eq!(one.get_range(0, -1).as_slice(), b"X");
        assert!(one.get_range(1, 1).is_empty());

        let s = sds("Hello");

        assert_eq!(s.get_range(0, -1).as_slice(), b"Hello");
    }

    #[test]
    fn test_transform_operations_cover_inline_and_heap_representations() {
        let inputs = [
            sds("  MiXeD  "),
            Sds::from_bytes(b" \tinner\t "),
            filled(b'a', Sds::INLINE_CAP - 2),
            filled(b'b', Sds::INLINE_CAP + 8),
        ];

        for input in inputs {
            let up = input.to_uppercase();
            let low = input.to_lowercase();
            let trimmed = input.trim();
            let replaced = input.replace(b"a", b"XY");
            let range = input.get_range(0, -1);

            for out in [&up, &low, &trimmed, &replaced, &range] {
                assert_canonical(out);
            }

            assert_eq!(range, input);

            let mut in_place = input.clone();
            let ptr_before = in_place.as_slice().as_ptr();
            let was_inline = in_place.is_inline();

            in_place.make_uppercase();

            assert_eq!(in_place.as_slice().as_ptr(), ptr_before);
            assert_eq!(in_place.is_inline(), was_inline);

            assert_canonical(&in_place);

            let mut ranged = input.clone();

            ranged.set_range(input.len(), b"!");

            assert_eq!(&ranged.as_slice()[..input.len()], input.as_slice());
            assert_eq!(ranged.as_slice()[input.len()], b'!');

            assert_canonical(&ranged);

            let mut gap = Sds::default();

            gap.set_range(2, b"Z");

            assert_eq!(gap.as_slice(), &[0, 0, b'Z']);

            assert_canonical(&gap);
        }
    }
}
