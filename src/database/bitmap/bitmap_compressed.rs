//! Bitmap Compressed.

#![allow(dead_code)]

use std::{
    cmp::Ordering,
    mem,
    ops::{BitAnd, BitOr, BitXor, Not},
};

use crate::Bitmap;

pub(crate) const CHUNK_BITS: usize = 1 << 16; // 1 * 12^16 = 65536
const CHUNK_BYTES: usize = CHUNK_BITS / 8;
pub(crate) const WORDS: usize = CHUNK_BITS / 64;

/// A bitmap container is converted back below this (hysteresis).
const BITS_SHRINK: u32 = 3072;

/// Largest run container: beyond this a bitmap is not bigger.
const RUNS_MAX: usize = 2048;

/// Dense bitmap shorter than this are never auto-compressed.
const MIN_COMPRESS_BYTES: usize = 4096;

/// Growth by more than this in one write triggers analysis before allocating.
const SPARSE_GAP: usize = 64 * 1024;

/// How often a compressed bitmap checks whether dense became cheaper.
const RECHECK_WRITES: u32 = 4096;

/// Largest array container: beyond this a bitmap is not bigger.
const ARRAY_MAX: usize = 4096;

pub(crate) type Words = [u64; WORDS];

// Три способа хранения одних и тех же бит. Программа выбирает наиболее
// выгодный по памяти.
// Array, представим Chunk на 65_536 бит., но включены всего три бита:
// 000000000000000000000000000000000000000000000000...
// Например, включены позиции: 10 | 500 | 6_000. Вопрос: зачем хранить все
// 65_536 бит? Мы можем просто записать Array(vec![10, 500, 6000]), то есть
// вместо хранения всей карты мы храним только номера включённых битов.
// Итог Array хранит только включённые позиции. Почему u16? потому что u16
// способен хранить числа от 0 до 65_535. И диапазон именно такой у одного Chunk
// и каждая позиция занимает ровно 2 байта: 3 позции * 2 байта = 6 байт.
// Bits - обычная битовая карта. Другая ситуация в Chunk включено очень много
// битов:
// 111111111111111111111111111111
// 111111111111111111111111111111
// 111111111111111111111111111111
// хранить тысячи номеров в Array уже невыгодно. Поэтому используем обычную
// битовую карту.
// const WORDS: usize = CHUNK_BITS / 64 получаем: 65_536 / 64 = 1024,
// то есть один Chunk состоит из 1024 чисел u64. Каждое u64 хранит 64 бита.
// Общий размер: 1024 * 8 байт = 8_192 байта. words - это сами данные, а card -
// кол-во включённых битов. card нужна, чтобы не пересчитывать каждый раз,
// сколько кол-во битов установлено. При включении нового бита card
// увеличивается при выключении card уменьшается.
// Runs - интервал. Представим:
// 000000000000111111111111111111111111111100000000, у нас есть длинная
// последовательность единиц. И возникает вопрос, а зачем хранить каждую единицу
// отдельно? Мы можем просто записать: Начало: 12 Конец: 39 например.
// Runs(vec! [
//   Run {
//     start: 10,
//     last: 20,
//   },
//   Run {
//     start: 5000,
//     last: 6000,
//   },
// ])
// Это означает: Включены биты 10-20. Вместо 11 отдельных позиций храним только
// две границы.
#[derive(Debug, Clone)]
pub(crate) enum Container {
    Array(Vec<u16>),                       // 2 bit on byte
    Bits { words: Box<Words>, card: u32 }, // 8192 bytes
    Runs(Vec<Run>),                        // 4 byte on range
}

#[derive(Debug, Clone)]
pub(crate) enum Repr {
    Dense(Bitmap),
    Compressed(CompressedBitmap),
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Run {
    pub(crate) start: u16,
    pub(crate) last: u16,
}

#[derive(Debug, Clone)]
pub(crate) struct Chunk {
    pub(crate) key: usize,
    pub(crate) container: Container,
}

/// Compressed bitmap with the same bit addressing as [`Bitmap`].
#[derive(Debug, Clone, Default)]
pub struct CompressedBitmap {
    /// Logical length in bytes
    pub(crate) len: usize,

    /// Non-empty chunks sorted bye key
    pub(crate) chunks: Vec<Chunk>,
}

// Проблема CompressedBitmap всегда хранит данные в сжатом виде. Но возникает
// проблема, если Bitmap плотный, например: 111111111111111111111111111111
// сжатие может быть не выгодным. Поэтому AdaptiveBitmap служит для
// автоматического переключения между двумя режимами:
// Dense - обычный Bitmap. Плотный массив для одного Chunk. и Compressed -
// сжатый Bitmap. Хранит только нужные Chunk и выбирает Array, Bits или Runs
/// Bitmap that switches between dense and compressed storage by itself.
#[derive(Debug, Clone)]
pub struct AdaptiveBitmap {
    pub(crate) repr: Repr,
    next_check: usize,
    writes: u32,
}

/// Memory and layout statistics of a bitmap.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BitmapStats {
    /// Size of the equivalent dense buffer
    pub logical_bytes: usize,

    /// Memory currently held by this instance
    pub memory_bytes: usize,

    /// Number of sparse containers
    pub array_containers: usize,

    /// Number of dense containers
    pub bitmap_containers: usize,

    /// Number of run containers
    pub run_containers: usize,
}

impl Container {
    /// Sets a bit and returns its previous value.
    fn set(
        &mut self,
        v: u16,
        value: bool,
    ) -> bool {
        match self {
            Self::Array(array) => match array.binary_search(&v) {
                Ok(i) => {
                    if !value {
                        array.remove(i);
                    }

                    true
                }
                Err(i) => {
                    if value {
                        array.insert(i, v);
                    }

                    false
                }
            },
            Self::Bits { words, card } => {
                let word = &mut words[usize::from(v) / 64];
                let mask = 1u64 << (v % 64);
                let old = *word & mask != 0;

                if old != value {
                    *word ^= mask;

                    if value {
                        *card += 1;
                    } else {
                        *card -= 1;
                    }
                }

                old
            }
            Self::Runs(runs) => {
                let i = runs.partition_point(|r| r.last < v);
                let old = runs.get(i).is_some_and(|r| r.start <= v);

                if value && !old {
                    let joins_left = i > 0 && u32::from(runs[i - 1].last) + 1 == u32::from(v);
                    let joins_right = runs
                        .get(i)
                        .is_some_and(|r| u32::from(v) + 1 == u32::from(r.start));

                    match (joins_left, joins_right) {
                        (true, true) => {
                            runs[i - 1].last = runs[i].last;
                            runs.remove(i);
                        }
                        (true, false) => runs[i - 1].last = v,
                        (false, true) => runs[i].start = v,
                        (false, false) => runs.insert(i, Run { start: v, last: v }),
                    }
                } else if !value && old {
                    let Run { start, last } = runs[i];

                    if start == last {
                        runs.remove(i);
                    } else if v == start {
                        runs[i].start += 1;
                    } else if v == last {
                        runs[i].last -= 1;
                    } else {
                        runs[i].last = v - 1;

                        runs.insert(i + 1, Run { start: v + 1, last });
                    }
                }
                old
            }
        }
    }

    // Array становится кандидатом на преобразование, когда количество элементов
    // превышает 4096 Runs становятся кандидатом на преобразование, когда
    // интервалов больше 2048
    // Bits начинает повторно оптимизироваться, когда количество установленных
    // битов падает до 3072 или меньше
    /// Switches representation once the current one stops paying off.
    fn rebalance(&mut self) {
        let (full, stale) = match self {
            Self::Array(array) => (false, array.len() > ARRAY_MAX),
            Self::Bits { card, .. } => (*card as usize == CHUNK_BITS, *card <= BITS_SHRINK),
            Self::Runs(runs) => (false, runs.len() > RUNS_MAX),
        };

        if full {
            *self = Self::Runs(vec![Run {
                start: 0,
                last: u16::MAX,
            }]);
        } else if stale {
            self.optimize();
        }
    }

    fn optimize(&mut self) {
        if let Some(best) = Self::from_words(&self.to_words()) {
            *self = best;
        }
    }

    /// Counts set bits in `[from, to]`, where `from < to <= 65536`.
    fn count_range(
        &self,
        from: u32,
        to: u32,
    ) -> usize {
        match self {
            Self::Array(array) => {
                array.partition_point(|&v| u32::from(v) < to)
                    - array.partition_point(|&v| u32::from(v) < from)
            }
            Self::Bits { words, .. } => {
                let first = from as usize / 64;
                let last = (to as usize - 1) / 64;

                (first..=last)
                    .map(|i| {
                        let mut w = words[i];
                        if i == first {
                            w &= !0u64 << (from % 64);
                        }
                        if i == last {
                            w &= !0u64 >> (63 - (to - 1) % 64);
                        }
                        w.count_ones() as usize
                    })
                    .sum()
            }
            Self::Runs(runs) => runs
                .iter()
                .map(|r| {
                    let start = u32::from(r.start).max(from);
                    let end = (u32::from(r.last) + 1).min(to);

                    end.saturating_sub(start) as usize
                })
                .sum(),
        }
    }

    /// Picks the smallest representation. Returns `None` for an empty chunk.
    pub(crate) fn from_words(words: &Words) -> Option<Self> {
        let mut card = 0usize; // сколько единиц
        let mut runs = 0usize; // сколько непрерывных групп единиц
        let mut carry = 0u64;

        for &w in words {
            card += w.count_ones() as usize;
            runs += (w & !((w << 1) | carry)).count_ones() as usize;
            carry = w >> 63;
        }

        if card == 0 {
            return None;
        }

        // расчитываем стоимость каждого варианта
        let array_bytes = if card <= ARRAY_MAX {
            card * 2
        } else {
            usize::MAX
        };
        let run_bytes = runs * mem::size_of::<Run>();

        Some(if array_bytes <= run_bytes && array_bytes <= CHUNK_BYTES {
            let mut array = Vec::with_capacity(card);

            for_each_one(words, |v| array.push(v));

            Self::Array(array)
        } else if run_bytes < CHUNK_BYTES {
            let mut out: Vec<Run> = Vec::with_capacity(runs);

            for_each_one(words, |v| match out.last_mut() {
                Some(run) if u32::from(run.last) + 1 == u32::from(v) => run.last = v,
                _ => out.push(Run { start: v, last: v }),
            });

            Self::Runs(out)
        } else {
            Self::Bits {
                words: Box::new(*words),
                card: card as u32,
            }
        })
    }

    pub(crate) fn to_words(&self) -> Box<Words> {
        let mut words = Box::new([0u64; WORDS]);

        match self {
            Self::Array(array) => {
                for &v in array {
                    words[usize::from(v) / 64] |= 1 << (v % 64);
                }
            }
            Self::Bits { words: bits, .. } => words.copy_from_slice(&bits[..]),
            Self::Runs(runs) => {
                for run in runs {
                    set_range(&mut words, run.start.into(), run.last.into());
                }
            }
        }

        words
    }

    fn contains(
        &self,
        v: u16,
    ) -> bool {
        match self {
            Self::Array(array) => array.binary_search(&v).is_ok(),
            Self::Bits { words, .. } => words[usize::from(v) / 64] & (1 << (v % 64)) != 0,
            Self::Runs(runs) => {
                let i = runs.partition_point(|r| r.last < v);

                runs.get(i).is_some_and(|r| r.start <= v)
            }
        }
    }

    const fn is_empty(&self) -> bool {
        match self {
            Self::Array(array) => array.is_empty(),
            Self::Bits { card, .. } => *card == 0,
            Self::Runs(runs) => runs.is_empty(),
        }
    }

    const fn heap_bytes(&self) -> usize {
        match self {
            Self::Array(array) => array.capacity() * mem::size_of::<u16>(),
            Self::Bits { .. } => mem::size_of::<Words>(),
            Self::Runs(runs) => runs.capacity() * mem::size_of::<Run>(),
        }
    }
}

impl CompressedBitmap {
    /// Creates an empty bitmap.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            len: 0,
            chunks: Vec::new(),
        }
    }

    /// Compresses a dense byte buffer.
    #[must_use]
    pub fn from_bytes(bytes: &[u8]) -> Self {
        let mut chunks = Vec::new();

        for (key, block) in bytes.chunks(CHUNK_BYTES).enumerate() {
            if block.iter().all(|&b| b == 0) {
                continue;
            }

            let mut words = [0u64; WORDS];

            for (i, &byte) in block.iter().enumerate() {
                // Bytes are MSB-first, words are LSB-first
                words[i / 8] |= u64::from(byte.reverse_bits()) << (8 * (i % 8));
            }

            if let Some(container) = Container::from_words(&words) {
                chunks.push(Chunk { key, container });
            }
        }

        Self {
            len: bytes.len(),
            chunks,
        }
    }

    // Включает или выключает определённый бит, но возвращает старое значение
    // бита, а не новое.
    // Например:
    // Было: 0
    // Вызываем set_bit(100, true)
    // Стало: 1
    // Возвращаем: false
    // Почему? Потому что до изменения бит был выключен.
    /// Sets a bit and returns its previous value.
    pub fn set_bit(
        &mut self,
        bit_offset: usize,
        value: bool,
    ) -> bool {
        self.len = self.len.max(bit_offset / 8 + 1);

        // Example: for bit #70_000
        // key = 70_000 / 65536 = 1
        // low = 70_000 % 65536 = 4464
        let key = bit_offset / CHUNK_BITS; // chunk key
        let low = bit_offset as u16; // position

        match self.find(key) {
            Ok(i) => {
                let container = &mut self.chunks[i].container;
                let old = container.set(low, value);

                if container.is_empty() {
                    self.chunks.remove(i);
                } else if old != value {
                    container.rebalance();
                }

                old
            }
            Err(i) => {
                if value {
                    let container = Container::Array(vec![low]);

                    self.chunks.insert(i, Chunk { key, container });
                }

                false
            }
        }
    }

    /// Returns the logical length in bytes.
    #[must_use]
    pub const fn byte_len(&self) -> usize {
        self.len
    }

    /// Returns the logical length in bits.
    #[must_use]
    pub const fn bit_len(&self) -> usize {
        self.len.saturating_mul(8)
    }

    /// Returns a bit; offsets beyond the length read as `false`.
    #[must_use]
    pub fn get_bit(
        &self,
        bit_offset: usize,
    ) -> bool {
        self.find(bit_offset / CHUNK_BITS)
            .is_ok_and(|i| self.chunks[i].container.contains(bit_offset as u16))
    }

    /// Counts set bits in the half-open range `[start, end]`.
    #[must_use]
    pub fn bitcount(
        &self,
        start: usize,
        end: usize,
    ) -> usize {
        let end = end.min(self.bit_len());

        if start >= end {
            return 0;
        }

        let first = self.chunks.partition_point(|c| c.key < start / CHUNK_BITS);
        let mut count = 0;

        for chunk in &self.chunks[first..] {
            let base = chunk.key * CHUNK_BITS;

            if base >= end {
                break;
            }

            let from = start.saturating_sub(base) as u32;
            let to = (end - base).min(CHUNK_BITS) as u32;

            count += chunk.container.count_range(from, to);
        }

        count
    }

    /// Counts all set bits.
    #[must_use]
    pub fn bitcount_all(&self) -> usize {
        self.bitcount(0, self.bit_len())
    }

    /// Decompresses bytes starting at `offset` into `out`.
    ///
    /// Only the check overlapping the requested window are expanded.
    pub fn read_bytes(
        &self,
        offset: usize,
        out: &mut [u8],
    ) {
        out.fill(0);

        let end = offset.saturating_add(out.len());
        let first = self
            .chunks
            .partition_point(|c| c.key < offset / CHUNK_BYTES);

        for chunk in &self.chunks[first..] {
            let base = chunk.key * CHUNK_BYTES;

            if base >= end {
                break;
            }

            let words = chunk.container.to_words();

            for pos in offset.max(base)..end.min(base + CHUNK_BYTES) {
                let i = pos - base;

                out[pos - offset] = ((words[i / 8] >> (8 * (i % 8))) as u8).reverse_bits();
            }
        }
    }

    /// Materializes the dense representation.
    #[must_use]
    pub fn to_dense(&self) -> Bitmap {
        let mut bytes = vec![0; self.len];

        self.read_bytes(0, &mut bytes);

        Bitmap {
            bytes,
            strategy: None,
        }
    }

    /// Re-analyzes every chunk and releases unused capacity.
    pub fn optimize(&mut self) {
        for chunk in &mut self.chunks {
            chunk.container.optimize();
        }

        self.chunks.shrink_to_fit();
    }

    /// Returns the memory held by this instance, excluding allocator overhead.
    #[must_use]
    pub fn memory_usage(&self) -> usize {
        mem::size_of::<Self>()
            + self.chunks.capacity() * mem::size_of::<Chunk>()
            + self
                .chunks
                .iter()
                .map(|c| c.container.heap_bytes())
                .sum::<usize>()
    }

    /// Returns layout compression statistics.
    #[must_use]
    pub fn stats(&self) -> BitmapStats {
        let mut stats = BitmapStats {
            logical_bytes: self.len,
            memory_bytes: self.memory_usage(),
            ..BitmapStats::default()
        };

        for chunk in &self.chunks {
            match chunk.container {
                Container::Array(_) => stats.array_containers += 1,
                Container::Bits { .. } => stats.bitmap_containers += 1,
                Container::Runs(_) => stats.run_containers += 1,
            }
        }

        stats
    }

    fn find(
        &self,
        key: usize,
    ) -> Result<usize, usize> {
        self.chunks.binary_search_by_key(&key, |c| c.key)
    }

    /// Merges two chunk lists. `keep_unpaired` is true for OR and XOR, where a
    /// chunk present on one side only is copied as is.
    fn combine(
        &self,
        rhs: &Self,
        len: usize,
        keep_unpaired: bool,
        op: fn(u64, u64) -> u64,
    ) -> Self {
        let (mut a, mut b) = (self.chunks.as_slice(), rhs.chunks.as_slice());
        let mut chunks = Vec::new();

        while let (Some(x), Some(y)) = (a.first(), b.first()) {
            match x.key.cmp(&y.key) {
                Ordering::Less => {
                    if keep_unpaired {
                        chunks.push(x.clone());
                    }

                    a = &a[1..];
                }
                Ordering::Greater => {
                    if keep_unpaired {
                        chunks.push(y.clone());
                    }

                    b = &b[1..];
                }
                Ordering::Equal => {
                    let mut words = x.container.to_words();
                    let other = y.container.to_words();

                    for (w, &o) in words.iter_mut().zip(other.as_ref()) {
                        *w = op(*w, o);
                    }

                    if let Some(container) = Container::from_words(&words) {
                        chunks.push(Chunk {
                            key: x.key,
                            container,
                        });
                    }

                    a = &a[1..];
                    b = &b[1..];
                }
            }
        }

        if keep_unpaired {
            chunks.extend_from_slice(a);
            chunks.extend_from_slice(b);
        }

        Self { len, chunks }
    }
}

impl AdaptiveBitmap {
    /// Creates an empty bitmap.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            repr: Repr::Dense(Bitmap::new()),
            next_check: MIN_COMPRESS_BYTES,
            writes: 0,
        }
    }

    /// Sets a bit and returns its previous value.
    pub fn set_bit(
        &mut self,
        bit_offset: usize,
        value: bool,
    ) -> bool {
        let needed = bit_offset / 8 + 1;

        // Decide before the dense buffer grows, so one far bit costs little
        if let Repr::Dense(dense) = &self.repr {
            let current = dense.as_bytes().len();
            let jump = needed.saturating_sub(current) > SPARSE_GAP;
            let grown = needed > current && needed >= self.next_check;

            if jump || grown {
                let compressed = CompressedBitmap::from(dense);

                self.next_check = needed.saturating_mul(2);

                if compressed.memory_usage() <= needed / 2 {
                    self.repr = Repr::Compressed(compressed);
                    self.writes = 0;
                }
            }
        }

        match &mut self.repr {
            Repr::Dense(dense) => dense.set_bit(bit_offset, value),
            Repr::Compressed(compressed) => {
                let old = compressed.set_bit(bit_offset, value);

                self.writes += 1;

                if self.writes >= RECHECK_WRITES {
                    self.writes = 0;

                    if compressed.memory_usage() >= compressed.bit_len() {
                        let dense = compressed.to_dense();

                        self.next_check = dense.as_bytes().len().saturating_mul(2);
                        self.repr = Repr::Dense(dense);
                    }
                }

                old
            }
        }
    }

    /// Returns a bit without decompressing the bitmap.
    #[must_use]
    pub fn get_bit(
        &self,
        bit_offset: usize,
    ) -> bool {
        match &self.repr {
            Repr::Dense(dense) => dense.get_bit(bit_offset),
            Repr::Compressed(compressed) => compressed.get_bit(bit_offset),
        }
    }

    /// Counts set bits in the half-open range `[start, end]`.
    #[must_use]
    pub fn bitcount(
        &self,
        start: usize,
        end: usize,
    ) -> usize {
        match &self.repr {
            Repr::Dense(dense) => dense.bitcount(start, end),
            Repr::Compressed(compressed) => compressed.bitcount(start, end),
        }
    }

    /// Returns `true` if the compressed representation is in use.
    #[must_use]
    pub const fn is_compressed(&self) -> bool {
        matches!(self.repr, Repr::Compressed(_))
    }

    /// Returns layout and compression statistics.
    #[must_use]
    pub fn stats(&self) -> BitmapStats {
        match &self.repr {
            Repr::Dense(dense) => BitmapStats {
                logical_bytes: dense.as_bytes().len(),
                memory_bytes: dense.memory_usage(),
                ..BitmapStats::default()
            },
            Repr::Compressed(compressed) => compressed.stats(),
        }
    }
}

impl BitmapStats {
    // Обычный Bitmap: 1 000 000 байт
    // Сжатый Bitmap: 1 000 байт
    /// Dense size devided by actual size; values above `1.0` mean savings.
    #[must_use]
    pub fn compression_ratio(&self) -> f64 {
        if self.memory_bytes == 0 {
            return 1.0;
        }

        self.logical_bytes as f64 / self.memory_bytes as f64
    }
}

impl From<&Bitmap> for CompressedBitmap {
    fn from(bitmap: &Bitmap) -> Self {
        Self::from_bytes(bitmap.as_bytes())
    }
}

impl PartialEq for CompressedBitmap {
    fn eq(
        &self,
        other: &Self,
    ) -> bool {
        self.len == other.len
            && self.chunks.len() == other.chunks.len()
            && self
                .chunks
                .iter()
                .zip(&other.chunks)
                .all(|(a, b)| a.key == b.key && a.container.to_words() == b.container.to_words())
    }
}

impl Default for AdaptiveBitmap {
    fn default() -> Self {
        Self::new()
    }
}

impl Eq for CompressedBitmap {}

impl BitAnd for &CompressedBitmap {
    type Output = CompressedBitmap;

    fn bitand(
        self,
        rhs: Self,
    ) -> Self::Output {
        self.combine(rhs, self.len.min(rhs.len), false, |a, b| a & b)
    }
}

impl BitOr for &CompressedBitmap {
    type Output = CompressedBitmap;

    fn bitor(
        self,
        rhs: Self,
    ) -> Self::Output {
        self.combine(rhs, self.len.max(rhs.len), true, |a, b| a | b)
    }
}

impl BitXor for &CompressedBitmap {
    type Output = CompressedBitmap;

    fn bitxor(
        self,
        rhs: Self,
    ) -> Self::Output {
        self.combine(rhs, self.len.max(rhs.len), true, |a, b| a ^ b)
    }
}

impl Not for &CompressedBitmap {
    type Output = CompressedBitmap;

    fn not(self) -> Self::Output {
        let mut chunks = Vec::new();

        for key in 0..self.len.div_ceil(CHUNK_BYTES) {
            let bits = (self.len - key * CHUNK_BYTES).min(CHUNK_BYTES) * 8;
            let container = match self.find(key) {
                Err(_) => Some(Container::Runs(vec![Run {
                    start: 0,
                    last: (bits - 1) as u16,
                }])),
                Ok(i) => {
                    let mut words = self.chunks[i].container.to_words();

                    for w in &mut *words {
                        *w = !*w;
                    }

                    if bits < CHUNK_BITS {
                        let (index, rest) = (bits / 64, bits % 64);

                        words[index] &= (1u64 << rest) - 1;
                        words[index + 1..].fill(0);
                    }

                    Container::from_words(&words)
                }
            };

            if let Some(container) = container {
                chunks.push(Chunk { key, container });
            }
        }

        CompressedBitmap {
            len: self.len,
            chunks,
        }
    }
}

fn set_range(
    words: &mut Words,
    start: usize,
    last: usize,
) {
    let (a, b) = (start / 64, last / 64);
    let low = !0u64 << (start % 64);
    let high = !0u64 >> (63 - last % 64);

    if a == b {
        words[a] |= low & high;
    } else {
        words[a] |= low;
        words[a + 1..b].fill(!0);
        words[b] |= high;
    }
}

fn for_each_one(
    words: &Words,
    mut f: impl FnMut(u16),
) {
    for (i, &word) in words.iter().enumerate() {
        let mut rest = word;

        while rest != 0 {
            f((i * 64 + rest.trailing_zeros() as usize) as u16);
            rest &= rest - 1;
        }
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use super::*;

    // Small deterministic generator, so no extra dev-dependency is needed.
    fn next(state: &mut u64) -> usize {
        *state ^= *state << 13;
        *state ^= *state >> 7;
        *state ^= *state << 17;
        *state as usize
    }

    fn random_pair(seed: u64) -> (Bitmap, CompressedBitmap) {
        let mut state = seed;
        let mut dense = Bitmap::new();
        let mut packed = CompressedBitmap::new();

        for _ in 0..3_000 {
            let start = next(&mut state) % 200_000;
            let width = 1 + next(&mut state) % 64;
            let value = next(&mut state).is_multiple_of(4);

            for bit in start..start + width {
                assert_eq!(packed.set_bit(bit, value), dense.set_bit(bit, value));
            }
        }

        (dense, packed)
    }

    #[test]
    fn test_matches_dense_model() {
        let (dense, mut packed) = random_pair(7);

        assert_eq!(packed.to_dense().bytes, dense.bytes);

        packed.optimize();

        assert_eq!(packed.to_dense().bytes, dense.bytes);
        assert_eq!(CompressedBitmap::from(&dense), packed);

        let mut state = 11;

        for _ in 0..500 {
            let a = next(&mut state) % 210_000;
            let b = next(&mut state) % 210_000;

            assert_eq!(packed.get_bit(a), dense.get_bit(a));
            assert_eq!(packed.bitcount(a, b), dense.bitcount(a, b));
        }
    }

    #[test]
    fn test_bit_operations_match_dense() {
        let (a, pa) = random_pair(1);
        let (b, pb) = random_pair(2);

        assert_eq!((&pa & &pb).to_dense().bytes, (&a & &b).bytes);
        assert_eq!((&pa | &pb).to_dense().bytes, (&a | &b).bytes);
        assert_eq!((&pa ^ &pb).to_dense().bytes, (&a ^ &b).bytes);
        assert_eq!((!&pa).to_dense().bytes, (!&a).bytes);
    }

    #[test]
    fn test_single_far_bit_stays_small() {
        let mut bitmap = AdaptiveBitmap::new();

        // Что такое: 1 << 30 это 2^30 = 1_073_741_824
        // Мы устанавливаем всего один бит, но на позиции больше миллиарда
        // Обычный плотный Bitmap потребовал бы примерно: 1_073_741_825/8 = 128
        // MiB но AdaptiveBitmap обнаруживает огромный скачок и пытается сжать
        // структуру В результате один установленный бит хранится в маленьком
        // Array внутри одного Chunk
        bitmap.set_bit(1 << 30, true);

        assert!(bitmap.is_compressed());
        assert!(bitmap.get_bit(1 << 30));
        assert!(bitmap.stats().memory_bytes < 1024);
        assert!(bitmap.stats().compression_ratio() > 100_000.0);
    }

    #[test]
    fn test_sequential_bits_become_runs() {
        let mut bitmap = CompressedBitmap::new();

        for bit in 0..100_000 {
            bitmap.set_bit(bit, true);
        }

        assert_eq!(bitmap.stats().run_containers, 2);
        assert_eq!(bitmap.bitcount_all(), 100_000);
        assert!(bitmap.memory_usage() < 512);
    }

    #[test]
    fn test_chunk_boundaries() {
        let mut bitmap = CompressedBitmap::new();

        #[allow(clippy::unreadable_literal)]
        let bits = [
            0, 1, 63, 64, 65, 127, 128, 129, 65535, 65536, 65537, 131071, 131072,
        ];

        for bit in bits {
            bitmap.set_bit(bit, true);
        }

        for bit in bits {
            assert!(bitmap.get_bit(bit));
        }

        assert!(!bitmap.get_bit(2));
        assert!(!bitmap.get_bit(65534));
    }

    #[test]
    fn test_empty_and_len_semantics() {
        let mut bm = CompressedBitmap::new();

        assert_eq!(bm.bit_len(), 0);
        assert!(!bm.get_bit(0));
        assert!(!bm.get_bit(10_000));
        assert_eq!(bm.bitcount(0, 10_000), 0);
        assert_eq!(bm.to_dense().as_bytes(), &[] as &[u8]);
        // setting false on missing bit grows logical length but creates no
        // chunk
        assert!(!bm.set_bit(100, false));
        assert_eq!(bm.bit_len(), 104); // byte 12 exists logically
        assert!(bm.chunks.is_empty());
        assert!(!bm.get_bit(100));
        // setting true is visible
        assert!(!bm.set_bit(100, true));
        assert!(bm.get_bit(100));
        assert_eq!(bm.bit_len(), 104);
        // clearing back removes chunk
        assert!(bm.set_bit(100, false));
        assert!(!bm.get_bit(100));
        assert!(bm.chunks.is_empty());
    }

    #[test]
    fn test_bitcount_and_read_bytes_windows() {
        let mut dense = Bitmap::new();
        let mut packed = CompressedBitmap::new();

        for bit in (0..20_000).step_by(3) {
            dense.set_bit(bit, true);
            packed.set_bit(bit, true);
        }

        let cases = [
            (0, 0),
            (0, 1),
            (5, 5),
            (7, 64),
            (63, 130),
            (8_000, 8_200),
            (65_500, 65_600),
            (0, 200_000),
        ];

        for (start, end) in cases {
            assert_eq!(
                packed.bitcount(start, end),
                dense.bitcount(start, end),
                "start={start} end={end}"
            );
        }

        let mut out_p = [0u8; 64];
        let mut out_d = [0u8; 64];

        for offset in [0, 1, 7, 8, 8191, 8192, 8193, 12_000] {
            out_p.fill(0);
            out_d.fill(0);
            packed.read_bytes(offset, &mut out_p);

            let end = (offset + out_d.len()).min(dense.bytes.len());

            if offset < dense.bytes.len() {
                out_d[..end - offset].copy_from_slice(&dense.bytes[offset..end]);
            }

            assert_eq!(out_p, out_d, "offset={offset}");
        }
    }

    #[test]
    fn test_from_bytes_roundtrip_and_empty_chunks() {
        let mut bytes = vec![0u8; 20_000];

        bytes[0] = 0b1010_0001;
        bytes[8191] = 0b0000_0001; // last byte of first chunk
        bytes[8192] = 0b1000_0000; // first byte of second chunk
        bytes[16_384] = 0b0101_0101; // third chunk

        let packed = CompressedBitmap::from_bytes(&bytes);
        let dense = Bitmap {
            bytes: bytes.clone(),
            strategy: None,
        };

        assert_eq!(packed.to_dense().bytes, dense.bytes);
        assert_eq!(packed.bit_len(), dense.bit_len());
        assert_eq!(packed.bitcount(0, packed.bit_len()), dense.bitcount_all());
        assert_eq!(packed.chunks.len(), 3);

        let empty = CompressedBitmap::from_bytes(&[0u8; 10_000]);

        assert!(empty.chunks.is_empty());
        assert_eq!(empty.bitcount(0, 80_000), 0);
    }

    #[test]
    fn test_bit_operations_lengths_and_edge_cases() {
        let (a, pa) = random_pair(21);
        let (b, pb) = random_pair(22);
        let and = &pa & &pb;
        let or = &pa | &pb;
        let xor = &pa ^ &pb;
        let not_a = !&pa;

        assert_eq!(and.bit_len(), pa.bit_len().min(pb.bit_len()));
        assert_eq!(or.bit_len(), pa.bit_len().max(pb.bit_len()));
        assert_eq!(xor.bit_len(), pa.bit_len().max(pb.bit_len()));
        assert_eq!(not_a.bit_len(), pa.bit_len());
        assert_eq!((&pa & &pb).to_dense().bytes, (&a & &b).bytes);
        assert_eq!((&pa | &pb).to_dense().bytes, (&a | &b).bytes);
        assert_eq!((&pa ^ &pb).to_dense().bytes, (&a ^ &b).bytes);

        let empty = CompressedBitmap::new();

        assert_eq!((&empty & &pa).to_dense().bytes, (&Bitmap::new() & &a).bytes);
        assert_eq!((&empty | &pa).to_dense().bytes, pa.to_dense().bytes);
        assert_eq!((&empty ^ &pa).to_dense().bytes, pa.to_dense().bytes);
        assert_eq!((!&empty).to_dense().bytes, Vec::<u8>::new());
        // NOT twice should restore original
        assert_eq!((!&not_a).to_dense().bytes, pa.to_dense().bytes);
    }

    #[test]
    fn test_optimize_preserves_semantics() {
        let (dense, mut packed) = random_pair(99);
        let mut dense2 = dense.clone();

        for bit in (1_000..2_000).step_by(2) {
            let v = bit % 4 == 0;

            packed.set_bit(bit, v);
            dense2.set_bit(bit, v);
        }

        let before = packed.clone();

        packed.optimize();

        assert_eq!(packed, before);
        assert_eq!(packed.to_dense().bytes, dense2.bytes);
        assert_eq!(packed.bitcount(0, packed.bit_len()), dense2.bitcount_all());
    }

    #[test]
    fn test_bitcount_all() {
        let empty = CompressedBitmap::new();

        assert_eq!(empty.bitcount_all(), 0);

        let (dense, packed) = random_pair(123);

        assert_eq!(packed.bitcount_all(), dense.bitcount_all());
        assert_eq!(packed.bitcount_all(), packed.bitcount(0, packed.bit_len()));

        let mut bytes = vec![0u8; 20_000];

        bytes[0] = 0xFF;
        bytes[8192] = 0b1010_0000;
        bytes[16_384] = 0b0000_0001;

        let packed = CompressedBitmap::from_bytes(&bytes);
        let dense = Bitmap {
            bytes,
            strategy: None,
        };

        assert_eq!(packed.bitcount_all(), dense.bitcount_all());
    }

    #[test]
    fn test_memory_usage() {
        let empty = CompressedBitmap::new();

        assert_eq!(empty.memory_usage(), mem::size_of::<CompressedBitmap>());

        let (dense, packed) = random_pair(77);
        let expected = mem::size_of::<CompressedBitmap>()
            + packed.chunks.capacity() * mem::size_of::<Chunk>()
            + packed
                .chunks
                .iter()
                .map(|c| c.container.heap_bytes())
                .sum::<usize>();

        assert_eq!(packed.memory_usage(), expected);
        assert!(packed.memory_usage() >= mem::size_of::<CompressedBitmap>());
        assert!(packed.memory_usage() > 0);
        assert_eq!(packed.bitcount_all(), dense.bitcount_all());

        let mut sparse = CompressedBitmap::new();

        sparse.set_bit(0, true);
        sparse.set_bit(65_536, true);

        let expected_sparse = mem::size_of::<CompressedBitmap>()
            + sparse.chunks.capacity() * mem::size_of::<Chunk>()
            + sparse
                .chunks
                .iter()
                .map(|c| c.container.heap_bytes())
                .sum::<usize>();

        assert_eq!(sparse.memory_usage(), expected_sparse);

        let mut optimized = sparse.clone();

        optimized.optimize();

        let expected_opt = mem::size_of::<CompressedBitmap>()
            + optimized.chunks.capacity() * mem::size_of::<Chunk>()
            + optimized
                .chunks
                .iter()
                .map(|c| c.container.heap_bytes())
                .sum::<usize>();

        assert_eq!(optimized.memory_usage(), expected_opt);
        assert!(optimized.memory_usage() <= sparse.memory_usage());
    }

    #[test]
    fn test_container_heap_bytes() {
        let array = Container::Array(Vec::with_capacity(10));

        assert_eq!(array.heap_bytes(), 10 * mem::size_of::<u16>());

        let bits = Container::Bits {
            words: Box::new([0u64; WORDS]),
            card: 0,
        };

        assert_eq!(bits.heap_bytes(), mem::size_of::<Words>());

        let runs = Container::Runs(Vec::with_capacity(3));

        assert_eq!(runs.heap_bytes(), 3 * mem::size_of::<Run>());
    }

    #[test]
    fn test_adaptive_empty_and_default() {
        let bm = AdaptiveBitmap::new();

        assert!(!bm.is_compressed());
        assert!(!bm.get_bit(0));
        assert!(!bm.get_bit(1_000_000));
        assert_eq!(bm.bitcount(0, 1_000_000), 0);

        let bm = AdaptiveBitmap::default();

        assert!(!bm.is_compressed());
    }

    #[test]
    fn test_adaptive_stays_dense_for_small_bitmap() {
        let mut bm = AdaptiveBitmap::new();
        let mut dense = Bitmap::new();

        for bit in [0usize, 1, 7, 8, 100, 1023, 4095] {
            assert_eq!(bm.set_bit(bit, true), dense.set_bit(bit, true));
        }

        assert!(!bm.is_compressed());

        for bit in [0usize, 1, 7, 8, 100, 1023, 4095, 5000] {
            assert_eq!(bm.get_bit(bit), dense.get_bit(bit));
        }

        assert_eq!(bm.bitcount(0, 5000), dense.bitcount(0, 5000));
    }

    #[test]
    fn test_adaptive_sparse_jump_preserves_bits() {
        let mut bm = AdaptiveBitmap::new();
        let mut dense = Bitmap::new();

        // first bit keeps it dense/small, second forces sparse jump
        for bit in [0usize, 1_000_000] {
            assert_eq!(bm.set_bit(bit, true), dense.set_bit(bit, true));
        }

        assert!(bm.is_compressed());
        assert!(bm.get_bit(0));
        assert!(bm.get_bit(1_000_000));
        assert!(!bm.get_bit(999_999));
        assert_eq!(bm.bitcount(0, 1_000_001), dense.bitcount(0, 1_000_001));
        assert_eq!(bm.bitcount(999_990, 1_000_010), 1);
    }

    #[test]
    fn test_adaptive_recheck_decompresses_when_dense_is_cheaper() {
        let mut bm = AdaptiveBitmap {
            repr: Repr::Compressed(CompressedBitmap::from_bytes(&[0b1001_0000])),
            next_check: 0,
            writes: RECHECK_WRITES - 1,
        };

        assert!(bm.is_compressed());
        // this write triggers recheck; memory_usage is much larger than bit_len
        // (8)
        assert!(!bm.set_bit(1, false));
        assert!(!bm.is_compressed());
        assert!(bm.get_bit(0));
        assert!(!bm.get_bit(1));
        assert!(!bm.get_bit(2));
        assert!(bm.get_bit(3));
        assert_eq!(bm.bitcount(0, 8), 2);
    }

    #[test]
    fn test_adaptive_recheck_keeps_compressed_when_not_cheaper() {
        let mut bytes = vec![0u8; CHUNK_BYTES];

        bytes[0] = 0b0000_0001;
        bytes[100] = 0b1000_0000;

        let mut bm = AdaptiveBitmap {
            repr: Repr::Compressed(CompressedBitmap::from_bytes(&bytes)),
            next_check: 0,
            writes: RECHECK_WRITES - 1,
        };

        assert!(bm.is_compressed());

        let old = bm.set_bit(8, true); // triggers recheck

        assert!(!old);
        assert!(bm.is_compressed());
        assert!(bm.get_bit(7));
        assert!(bm.get_bit(8));
        assert!(bm.get_bit(800));
        assert_eq!(bm.bitcount(0, CHUNK_BITS), 3);
    }

    #[test]
    fn test_container_rebalance_transitions() {
        // full bitset collapses into a single full run
        let mut full = Container::Bits {
            words: Box::new([!0u64; WORDS]),
            card: 65_536,
        };

        full.rebalance();

        match &full {
            Container::Runs(r) => {
                assert_eq!(r.len(), 1);
                assert_eq!((r[0].start, r[0].last), (0, u16::MAX));
            }
            _ => panic!("expected runs"),
        }

        // low-cardinality bitset is re-optimized into a compact form
        let mut sparse = Container::Bits {
            words: Box::new([0u64; WORDS]),
            card: 100,
        };

        if let Container::Bits { words, .. } = &mut sparse {
            words[0] = !0;
            words[1] = (1u64 << 36) - 1;
        }

        sparse.rebalance();

        assert!(matches!(sparse, Container::Runs(_)));

        // oversized array is re-encoded; isolated bits are best as a bitmap
        let mut array = Container::Array(
            (0..4097usize)
                .map(|i| u16::try_from(i * 2).expect("fits"))
                .collect(),
        );

        array.rebalance();

        assert!(matches!(array, Container::Bits { .. }));

        // too many runs fall back to an array when it is smaller
        let mut runs = Container::Runs(
            (0..2049usize)
                .map(|i| {
                    let v = u16::try_from(i * 2).expect("fits");
                    Run { start: v, last: v }
                })
                .collect(),
        );

        runs.rebalance();

        assert!(matches!(runs, Container::Array(_)));
    }

    #[test]
    fn test_from_words_container_boundaries() {
        let empty = Box::new([0u64; WORDS]);

        assert!(Container::from_words(&empty).is_none());

        // exactly ARRAY_MAX isolated bits -> array container
        let mut words = Box::new([0u64; WORDS]);

        for i in 0..4096usize {
            let bit = i * 2;
            words[bit / 64] |= 1u64 << (bit % 64);
        }

        assert!(matches!(
            Container::from_words(&words),
            Some(Container::Array(_))
        ));

        // one bit past ARRAY_MAX with too many runs -> bitmap container
        let bit = 8192usize;

        words[bit / 64] |= 1u64 << (bit % 64);

        assert!(matches!(
            Container::from_words(&words),
            Some(Container::Bits { .. })
        ));

        // RUNS_MAX * 4 bytes == CHUNK_BYTES: 2047 runs fit, 2048 do not
        let mut w = Box::new([0u64; WORDS]);

        for i in 0..2047usize {
            set_range(&mut w, i * 4, i * 4 + 2);
        }

        assert!(matches!(
            Container::from_words(&w),
            Some(Container::Runs(_))
        ));

        let mut w = Box::new([0u64; WORDS]);

        for i in 0..2048usize {
            set_range(&mut w, i * 4, i * 4 + 2);
        }

        assert!(matches!(
            Container::from_words(&w),
            Some(Container::Bits { .. })
        ));
    }

    #[test]
    fn test_runs_set_edge_cases() {
        // filling the gap merges two adjacent runs
        let mut runs = Container::Runs(vec![
            Run {
                start: 10,
                last: 20,
            },
            Run {
                start: 22,
                last: 30,
            },
        ]);

        assert!(!runs.set(21, true));

        match &runs {
            Container::Runs(r) => {
                assert_eq!(r.len(), 1);
                assert_eq!((r[0].start, r[0].last), (10, 30));
            }
            _ => panic!("expected runs"),
        }

        // clearing in the middle splits the run
        assert!(runs.set(15, false));

        match &runs {
            Container::Runs(r) => {
                assert_eq!(r.len(), 2);
                assert_eq!((r[0].start, r[0].last), (10, 14));
                assert_eq!((r[1].start, r[1].last), (16, 30));
            }
            _ => panic!("expected runs"),
        }

        // clearing start and last shaves the run
        assert!(runs.set(10, false));
        assert!(runs.set(30, false));

        match &runs {
            Container::Runs(r) => {
                assert_eq!(r.len(), 2);
                assert_eq!((r[0].start, r[0].last), (11, 14));
                assert_eq!((r[1].start, r[1].last), (16, 29));
            }
            _ => panic!("expected runs"),
        }

        // single-bit run disappears
        let mut one = Container::Runs(vec![Run { start: 5, last: 5 }]);

        assert!(one.set(5, false));
        assert!(one.is_empty());

        // no-op operations keep the run list intact
        let mut runs = Container::Runs(vec![Run { start: 7, last: 9 }]);

        assert!(runs.set(8, true));
        assert!(!runs.set(100, false));

        match &runs {
            Container::Runs(r) => {
                assert_eq!(r.len(), 1);
                assert_eq!((r[0].start, r[0].last), (7, 9));
            }
            _ => panic!("expected runs"),
        }
    }

    #[test]
    fn test_equality_across_representations() {
        let array = CompressedBitmap {
            len: 1,
            chunks: vec![Chunk {
                key: 0,
                container: Container::Array(vec![0, 3]),
            }],
        };
        let runs = CompressedBitmap {
            len: 1,
            chunks: vec![Chunk {
                key: 0,
                container: Container::Runs(vec![
                    Run { start: 0, last: 0 },
                    Run { start: 3, last: 3 },
                ]),
            }],
        };

        assert_eq!(array, runs);

        let different_len = CompressedBitmap {
            len: 2,
            chunks: runs.chunks.clone(),
        };

        assert_ne!(array, different_len);

        let different_bits = CompressedBitmap {
            len: 1,
            chunks: vec![Chunk {
                key: 0,
                container: Container::Array(vec![0, 4]),
            }],
        };

        assert_ne!(array, different_bits);
    }

    #[test]
    fn test_bit_operations_asymmetric_chunks() {
        let mut dense_a = Bitmap::new();
        let mut a = CompressedBitmap::new();

        for bit in [0usize, 1, 5] {
            dense_a.set_bit(bit, true);
            a.set_bit(bit, true);
        }

        let mut dense_b = Bitmap::new();
        let mut b = CompressedBitmap::new();
        let far = 2 * CHUNK_BITS + 3;

        dense_b.set_bit(far, true);
        b.set_bit(far, true);

        // unpaired chunks are dropped by AND and kept by OR/XOR
        let and = &a & &b;

        assert!(and.chunks.is_empty());
        assert_eq!(and.to_dense().bytes, (&dense_a & &dense_b).bytes);
        assert_eq!((&a | &b).to_dense().bytes, (&dense_a | &dense_b).bytes);
        assert_eq!((&a ^ &b).to_dense().bytes, (&dense_a ^ &dense_b).bytes);

        // same chunk, disjoint bits: AND empties the chunk and drops it
        let mut dense_c = Bitmap::new();
        let mut c = CompressedBitmap::new();

        dense_c.set_bit(2, true);
        c.set_bit(2, true);

        let and = &a & &c;

        assert!(and.chunks.is_empty());
        assert_eq!(and.to_dense().bytes, (&dense_a & &dense_c).bytes);
    }

    #[test]
    fn test_bitcount_and_read_bytes_clamping() {
        let mut dense = Bitmap::new();
        let mut packed = CompressedBitmap::new();

        for bit in (0..500).step_by(7) {
            dense.set_bit(bit, true);
            packed.set_bit(bit, true);
        }

        assert_eq!(packed.bitcount(10, 10), 0);
        assert_eq!(packed.bitcount(400, 100), 0);
        assert_eq!(packed.bitcount(0, usize::MAX), dense.bitcount_all());
        assert_eq!(
            packed.bitcount(490, usize::MAX),
            dense.bitcount(490, dense.bit_len())
        );

        let mut out = [0u8; 32];

        packed.read_bytes(10_000, &mut out);

        assert!(out.iter().all(|&b| b == 0));

        let mut out = [0xAAu8; 32];
        let offset = 60;

        packed.read_bytes(offset, &mut out);

        let len = packed.bit_len() / 8;

        assert!(out[len - offset..].iter().all(|&b| b == 0));
    }

    #[test]
    fn test_not_chunk_boundary_lengths() {
        // 128 bits: multiple of 64, below CHUNK_BITS
        let mut bytes = vec![0u8; 16];

        bytes[0] = 0xFF;
        bytes[15] = 0x0F;

        let packed = CompressedBitmap::from_bytes(&bytes);
        let dense = Bitmap {
            bytes,
            strategy: None,
        };

        assert_eq!((!&packed).to_dense().bytes, (!&dense).bytes);

        // 64 bits: exact single-word boundary at the start of a chunk
        let bytes = vec![0xFFu8; 8];
        let packed = CompressedBitmap::from_bytes(&bytes);
        let dense = Bitmap {
            bytes,
            strategy: None,
        };

        assert_eq!((!&packed).to_dense().bytes, vec![0u8; 8]);
        assert_eq!((!&packed).to_dense().bytes, (!&dense).bytes);
    }

    #[test]
    fn test_adaptive_grown_path_switches() {
        let mut bm = AdaptiveBitmap::new();

        assert!(!bm.set_bit(0, true));
        // growth crosses MIN_COMPRESS_BYTES without a sparse gap
        assert!(!bm.set_bit(33_000, true));
        assert!(bm.is_compressed());
        assert!(bm.get_bit(0));
        assert!(bm.get_bit(33_000));
        assert_eq!(bm.next_check, 8252);
        assert_eq!(bm.writes, 1);
    }

    #[test]
    fn test_default_and_from_empty_bitmap() {
        let default = CompressedBitmap::default();

        assert_eq!(default.bit_len(), 0);
        assert!(default.chunks.is_empty());

        let empty = Bitmap::new();
        let packed = CompressedBitmap::from(&empty);

        assert_eq!(packed.bit_len(), 0);
        assert!(packed.chunks.is_empty());
        assert_eq!(packed, default);
    }

    #[test]
    fn test_bitmap_compress_matches_from_and_roundtrip() {
        let mut dense = Bitmap::new();

        for bit in [0usize, 7, 8, 65_535, 65_536, 131_071] {
            dense.set_bit(bit, true);
        }

        let packed = dense.compress();

        assert_eq!(packed, CompressedBitmap::from(&dense));
        assert_eq!(packed.bit_len(), dense.bit_len());
        assert_eq!(packed.to_dense().bytes, dense.bytes);
        assert_eq!(packed.bitcount_all(), dense.bitcount_all());

        let empty = Bitmap::new().compress();

        assert_eq!(empty.bit_len(), 0);
        assert!(empty.chunks.is_empty());
    }

    #[test]
    fn test_bitmap_compress_sequential_is_small() {
        let mut dense = Bitmap::with_capacity(100_000);

        for bit in 0..100_000 {
            dense.set_bit(bit, true);
        }

        let packed = dense.compress();

        assert_eq!(packed.bitcount_all(), 100_000);
        assert_eq!(packed.to_dense().bytes, dense.bytes);
        assert_eq!(packed.stats().run_containers, 2);
        assert!(packed.memory_usage() < dense.memory_usage());
        assert!(packed.stats().compression_ratio() > 1.0);
    }

    #[test]
    fn test_dense_bitmap_memory_usage() {
        let empty = Bitmap::new();

        assert_eq!(empty.memory_usage(), mem::size_of::<Bitmap>());

        let mut bitmap = Bitmap::with_capacity(1024);

        assert_eq!(
            bitmap.memory_usage(),
            mem::size_of::<Bitmap>() + bitmap.bytes.capacity()
        );
        assert!(bitmap.memory_usage() >= mem::size_of::<Bitmap>() + 128);

        bitmap.set_bit(10_000, true);

        assert_eq!(
            bitmap.memory_usage(),
            mem::size_of::<Bitmap>() + bitmap.bytes.capacity()
        );
    }

    #[test]
    fn test_bitmap_stats_default_and_ratio() {
        let stats = BitmapStats::default();

        assert_eq!(stats.logical_bytes, 0);
        assert_eq!(stats.memory_bytes, 0);
        assert_eq!(
            stats.array_containers + stats.bitmap_containers + stats.run_containers,
            0
        );
        assert!((stats.compression_ratio() - 1.0).abs() < f64::EPSILON);

        let stats = BitmapStats {
            logical_bytes: 100,
            memory_bytes: 50,
            ..BitmapStats::default()
        };

        assert!((stats.compression_ratio() - 2.0).abs() < f64::EPSILON);

        let stats = BitmapStats {
            logical_bytes: 25,
            memory_bytes: 100,
            ..BitmapStats::default()
        };

        assert!((stats.compression_ratio() - 0.25).abs() < f64::EPSILON);
    }

    #[test]
    fn test_compressed_stats_container_counts() {
        let mut bytes = vec![0u8; 3 * CHUNK_BYTES];

        // chunk 0: two isolated bits -> array container
        bytes[0] = 0b1000_0000;
        bytes[50] = 0b0000_0001;
        // chunk 1: all ones -> full run container
        bytes[CHUNK_BYTES..2 * CHUNK_BYTES].fill(0xFF);
        // chunk 2: alternating bytes -> bitmap container
        bytes[2 * CHUNK_BYTES..].fill(0xAA);

        let packed = CompressedBitmap::from_bytes(&bytes);
        let stats = packed.stats();

        assert_eq!(stats.logical_bytes, bytes.len());
        assert_eq!(stats.memory_bytes, packed.memory_usage());
        assert_eq!(stats.array_containers, 1);
        assert_eq!(stats.run_containers, 1);
        assert_eq!(stats.bitmap_containers, 1);
        assert_eq!(packed.to_dense().bytes, bytes);
    }

    #[test]
    fn test_adaptive_stats_dense_and_compressed() {
        let mut bm = AdaptiveBitmap::new();

        assert_eq!(bm.stats().logical_bytes, 0);
        assert_eq!(bm.stats().memory_bytes, mem::size_of::<Bitmap>());
        assert_eq!(bm.stats().array_containers, 0);

        bm.set_bit(0, true);
        bm.set_bit(100, true);

        match &bm.repr {
            Repr::Dense(dense) => {
                let stats = bm.stats();

                assert_eq!(stats.logical_bytes, dense.as_bytes().len());
                assert_eq!(stats.memory_bytes, dense.memory_usage());
                assert_eq!(stats.array_containers, 0);
                assert_eq!(stats.bitmap_containers, 0);
                assert_eq!(stats.run_containers, 0);
            }
            Repr::Compressed(_) => panic!("expected dense"),
        }

        // sparse jump switches to compressed storage
        bm.set_bit(1_000_000, true);

        assert!(bm.is_compressed());

        match &bm.repr {
            Repr::Compressed(compressed) => {
                let stats = bm.stats();

                assert_eq!(stats, compressed.stats());
                assert!(stats.compression_ratio() > 1.0);
            }
            Repr::Dense(_) => panic!("expected compressed"),
        }
    }

    #[test]
    fn test_bitmap_compress_zero_filled_and_tail() {
        // non-zero logical length but no set bits
        let dense = Bitmap::with_capacity(10_000);
        let packed = dense.compress();

        assert_eq!(packed.bit_len(), 10_000);
        assert!(packed.chunks.is_empty());
        assert_eq!(packed.to_dense().bytes, dense.bytes);
        assert_eq!(packed.bitcount_all(), 0);

        let stats = packed.stats();

        assert_eq!(
            stats.array_containers + stats.bitmap_containers + stats.run_containers,
            0
        );

        // bit in the last (non-chunk-aligned) byte
        let mut dense = Bitmap::with_capacity(20_000);

        dense.set_bit(19_999, true);

        let packed = dense.compress();

        assert_eq!(packed.bit_len(), dense.bit_len());
        assert_eq!(packed.to_dense().bytes, dense.bytes);
        assert!(packed.get_bit(19_999));
        assert_eq!(packed.bitcount_all(), 1);
    }

    #[test]
    fn test_bitmap_compress_random_matches_packed_model() {
        let (dense, packed) = random_pair(4242);
        let compressed = dense.compress();

        // PartialEq compares logical content, not the chosen encodings
        assert_eq!(compressed, packed);
        assert_eq!(compressed.bit_len(), packed.bit_len());
        assert_eq!(compressed.to_dense().bytes, dense.bytes);
        assert_eq!(compressed.bitcount_all(), dense.bitcount_all());
    }

    #[test]
    fn test_alternating_bits_worst_case_for_runs() {
        let mut dense = Bitmap::new();
        let mut packed = CompressedBitmap::new();

        // One set bit every two offsets across two full chunks.
        for i in 0..CHUNK_BITS {
            let bit = i * 2;

            dense.set_bit(bit, true);
            packed.set_bit(bit, true);
        }

        assert_eq!(packed.bit_len(), dense.bit_len());
        assert_eq!(packed.bitcount_all(), CHUNK_BITS);
        assert_eq!(packed.to_dense().bytes, dense.bytes);
        assert_eq!(packed.stats().run_containers, 0);
        assert_eq!(packed.stats().bitmap_containers, 2);

        // Clearing every other set bit preserves dense semantics.
        for i in (0..CHUNK_BITS).step_by(2) {
            let bit = i * 2;

            assert!(packed.set_bit(bit, false));

            dense.set_bit(bit, false);
        }

        assert_eq!(packed.bitcount_all(), CHUNK_BITS / 2);
        assert_eq!(packed.to_dense().bytes, dense.bytes);
    }

    #[test]
    fn test_full_chunk_through_set_bit() {
        let mut packed = CompressedBitmap::new();

        for bit in 0..CHUNK_BITS {
            packed.set_bit(bit, true);
        }

        assert_eq!(packed.bit_len(), CHUNK_BITS);
        assert_eq!(packed.bitcount_all(), CHUNK_BITS);
        assert_eq!(packed.chunks.len(), 1);

        match &packed.chunks[0].container {
            Container::Runs(runs) => {
                assert_eq!(runs.len(), 1);
                assert_eq!((runs[0].start, runs[0].last), (0, u16::MAX));
            }
            other => panic!("expected a single full run, got {other:?}"),
        }

        // Clearing the middle splits the full run into two.
        assert!(packed.set_bit(CHUNK_BITS / 2, false));
        assert_eq!(packed.bitcount_all(), CHUNK_BITS - 1);

        match &packed.chunks[0].container {
            Container::Runs(runs) => {
                assert_eq!(runs.len(), 2);
                assert_eq!((runs[0].start, runs[0].last), (0, 32_767));
                assert_eq!((runs[1].start, runs[1].last), (32_769, u16::MAX));
            }
            other => panic!("expected runs after split, got {other:?}"),
        }
    }

    #[test]
    fn test_clearing_last_bit_removes_chunk() {
        let mut packed = CompressedBitmap::new();

        assert!(!packed.set_bit(100_000, true));
        assert_eq!(packed.chunks.len(), 1);
        assert!(packed.get_bit(100_000));
        assert!(packed.set_bit(100_000, false));
        assert!(packed.chunks.is_empty());
        assert_eq!(packed.bitcount_all(), 0);
        // Logical length keeps growing even when the chunk is removed.
        assert_eq!(packed.bit_len(), (100_000 / 8 + 1) * 8);
        assert_eq!(
            packed.stats().array_containers
                + packed.stats().bitmap_containers
                + packed.stats().run_containers,
            0
        );
        assert!(packed.to_dense().bytes.iter().all(|&b| b == 0));
        // A clear on a missing chunk is a no-op but still grows the length.
        assert!(!packed.set_bit(200_000, false));
        assert!(packed.chunks.is_empty());
        assert_eq!(packed.bit_len(), (200_000 / 8 + 1) * 8);
    }
}
