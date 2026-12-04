//! Geohash encoding, decoding, and cell traversal helpers.
//!
//! Provides [`Geohash`] values at selectable precisions, cardinal-neighbor
//! lookup, parent/child navigation, and bounding-box range generation.

use crate::{database::BoundingBox, GeoPoint};

/// Base32 alphabet used by geohash strings.
const BASE32: &[u8; 32] = b"0123456789bcdefghjkmnpqrstuvwxyz";

/// Reverse lookup table mapping ASCII geohash characters to base32 values.
const BASE32_REV: [i8; 128] = build_base32_rev();

/// Represents one of the four cardinal directions used for geohash adjacency.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// The adjacent cell to the north
    North,

    /// The adjacent cell to the south
    South,

    /// The adjacent cell to the east
    East,

    /// The adjacent cell to the west
    West,
}

/// Defines the number of base32 characters used to represent a geohash.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GeohashPrecision {
    /// Four-character geohash precision.
    VeryLow = 4,

    /// Five-character geohash precision.
    Low = 5,

    /// Six-character geohash precision.
    Medium = 6,

    /// Seven-character geohash precision.
    High = 7,

    /// Eight-character geohash precision.
    VeryHigh = 8,

    /// Nine-character geohash precision.
    UltraHigh = 9,

    /// Ten-character geohash precision.
    Precise = 10,

    /// Eleven-character geohash precision.
    VeryPrecise = 11,

    /// Twelve-character geohash precision.
    UltraPrecise = 12,
}

/// Stores a geohash string together with its character precision.
// A readable string representation is used here; the storage layer may keep a
// packed form instead.
// NOTE: this will be replaced with `SmallVec<[u8; 12]>` or `[u8; 12]` + len in
// the future.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Geohash {
    /// The encoded geohash value
    pub hash: String,

    /// The number of characters in the encoded hash
    precision: usize,
}

impl GeohashPrecision {
    #[allow(clippy::trivially_copy_pass_by_ref)]
    /// Returns the approximate linear size of a cell at this precision.
    #[must_use]
    pub const fn cell_size_meters(&self) -> f64 {
        match self {
            GeohashPrecision::VeryLow => 20_000.0,
            GeohashPrecision::Low => 4_900.0,
            GeohashPrecision::Medium => 1_200.0,
            GeohashPrecision::High => 153.0,
            GeohashPrecision::VeryHigh => 38.0,
            GeohashPrecision::UltraHigh => 4.8,
            GeohashPrecision::Precise => 1.2,
            GeohashPrecision::VeryPrecise => 0.149,
            GeohashPrecision::UltraPrecise => 0.037,
        }
    }

    /// Selects a geohash precision suitable for the supplied search radius.
    #[must_use]
    pub fn from_radius(radius_m: f64) -> Self {
        if radius_m > 10_000.0 {
            GeohashPrecision::VeryLow
        } else if radius_m > 2_500.0 {
            GeohashPrecision::Low
        } else if radius_m > 600.0 {
            GeohashPrecision::Medium
        } else if radius_m > 80.0 {
            GeohashPrecision::High
        } else if radius_m > 20.0 {
            GeohashPrecision::VeryHigh
        } else if radius_m > 2.5 {
            GeohashPrecision::UltraHigh
        } else if radius_m > 0.6 {
            GeohashPrecision::Precise
        } else if radius_m > 0.075 {
            GeohashPrecision::VeryPrecise
        } else {
            GeohashPrecision::UltraPrecise
        }
    }
}

impl Geohash {
    /// Encodes a geographic point using the specified precision.
    #[must_use]
    pub fn encode(
        point: GeoPoint,
        precision: GeohashPrecision,
    ) -> Self {
        Self::encode_with_chars(point, precision as usize)
    }

    /// Encodes a geographic point using an explicit character count.
    #[must_use]
    pub fn encode_with_chars(
        point: GeoPoint,
        chars: usize,
    ) -> Self {
        let chars = chars.clamp(4, 12);
        let hash = encode_base32(point.lon, point.lat, chars);
        Self {
            hash,
            precision: chars,
        }
    }

    /// Decodes the hash to the center point of its geographic cell.
    #[must_use]
    pub fn decode(&self) -> GeoPoint {
        decode_base32(&self.hash)
    }

    /// Returns the geographic bounding box represented by this hash.
    #[must_use]
    pub fn decode_bbox(&self) -> BoundingBox {
        decode_bbox(&self.hash)
    }

    /// Returns the encoded hash as a string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.hash
    }

    /// Returns the number of base32 characters in this hash.
    #[must_use]
    pub const fn precision(&self) -> usize {
        self.precision
    }

    /// Computes the adjacent cell in the specified cardinal direction.
    #[must_use]
    pub fn neighbor(
        &self,
        direction: Direction,
    ) -> Self {
        let bbox = self.decode_bbox();
        // Ширина и высота ячейки
        let cell_width = bbox.max_lon - bbox.min_lon;
        let cell_height = bbox.max_lat - bbox.min_lat;

        let center = GeoPoint {
            lon: f64::midpoint(bbox.min_lon, bbox.max_lon),
            lat: f64::midpoint(bbox.min_lat, bbox.max_lat),
        };

        let new_point = match direction {
            Direction::North => GeoPoint {
                lon: center.lon,
                lat: center.lat + cell_height,
            },
            Direction::South => GeoPoint {
                lon: center.lon,
                lat: center.lat - cell_height,
            },
            Direction::East => GeoPoint {
                lon: center.lon + cell_width,
                lat: center.lat,
            },
            Direction::West => GeoPoint {
                lon: center.lon - cell_width,
                lat: center.lat,
            },
        };

        Geohash::encode_with_chars(new_point, self.precision)
    }

    /// Returns the four cardinal neighbors of this cell.
    // Возвращает 4 основных соседа (север, юг, восток, запад).
    // Соседи по диагонали пока намеренно исключены.
    // При необходимости можно расширить до 8-направленной смежности.
    #[must_use]
    pub fn all_neighbors(&self) -> Vec<Geohash> {
        let n = self.neighbor(Direction::North);
        let s = self.neighbor(Direction::South);
        let e = self.neighbor(Direction::East);
        let w = self.neighbor(Direction::West);

        vec![n, s, e, w]
    }

    /// Checks whether this hash starts with the specified prefix.
    #[must_use]
    pub fn has_prefix(
        &self,
        prefix: &str,
    ) -> bool {
        self.hash.starts_with(prefix)
    }

    /// Returns at most `len` leading characters of this hash.
    #[must_use]
    pub fn prefix(
        &self,
        len: usize,
    ) -> String {
        self.hash.chars().take(len.min(self.precision)).collect()
    }

    /// Returns the parent cell by removing the final hash character.
    #[must_use]
    pub fn parent(&self) -> Option<Geohash> {
        if self.precision <= 1 {
            return None;
        }

        Some(Geohash {
            hash: self.prefix(self.precision - 1),
            precision: self.precision - 1,
        })
    }

    /// Returns all 32 cells one character more precise than this cell.
    #[must_use]
    pub fn children(&self) -> Vec<Geohash> {
        if self.precision >= 12 {
            return vec![];
        }

        (0..32)
            .map(|i| {
                let mut child_hash = self.hash.clone();
                child_hash.push(BASE32[i] as char);
                Geohash {
                    hash: child_hash,
                    precision: self.precision + 1,
                }
            })
            .collect()
    }
}

/// Generates geohash prefixes intended to cover a geographic bounding box.
#[must_use]
pub fn geohash_ranges_for_bbox(
    bbox: &BoundingBox,
    precision: GeohashPrecision,
) -> Vec<String> {
    let chars = precision as usize;
    // кодируем углы bbox
    let sw = encode_base32(bbox.min_lon, bbox.min_lat, chars);
    let ne = encode_base32(bbox.max_lon, bbox.max_lat, chars);

    // если это одна ячейка, возвращаем её
    if sw == ne {
        return vec![sw];
    }

    // находим общий префикс
    let common_prefix_len = sw
        .chars()
        .zip(ne.chars())
        .take_while(|(a, b)| a == b)
        .count();

    if common_prefix_len == 0 {
        // нет общего префикса - покрываем весь мир (редкий случай)
        return vec![String::new()];
    }

    // генерируем все возможные хэши с общим префиксом
    let mut ranges = Vec::new();

    generate_ranges_recursive(&sw[..common_prefix_len], chars, &mut ranges);

    ranges
}

/// Recursively enumerates every base32 suffix needed to reach `target_len`.
// NOTE: может генерировать множество диапазонов для больших ограничивающих
// прямоугольников;
// ожидается, что вызывающая сторона ограничит точность.
fn generate_ranges_recursive(
    prefix: &str,
    target_len: usize,
    results: &mut Vec<String>,
) {
    if prefix.len() >= target_len {
        results.push(prefix.to_string());

        return;
    }

    // Генерация всех 32-х вариантов следующего символа
    for &ch in BASE32 {
        let mut next = prefix.to_string();

        next.push(ch as char);

        generate_ranges_recursive(&next, target_len, results);
    }
}

/// Encodes longitude and latitude by repeatedly bisecting their coordinate
/// intervals and interleaving the resulting bits.
fn encode_base32(
    lon: f64,
    lat: f64,
    chars: usize,
) -> String {
    let mut lon_min = -180.0;
    let mut lon_max = 180.0;
    let mut lat_min = -90.0;
    let mut lat_max = 90.0;
    let mut hash = String::with_capacity(chars);
    let mut bits = 0u8;
    let mut bit_count = 0;

    // Производим чередование битов долготы/широты
    for _ in 0..chars * 5 {
        let is_lon = bit_count % 2 == 0;
        let (v, min, max) = if is_lon {
            (lon, &mut lon_min, &mut lon_max)
        } else {
            (lat, &mut lat_min, &mut lat_max)
        };
        let mid = f64::midpoint(*min, *max);

        if v >= mid {
            bits |= 1 << (4 - (bit_count % 5));
            *min = mid;
        } else {
            *max = mid;
        }

        bit_count += 1;

        if bit_count % 5 == 0 {
            hash.push(BASE32[bits as usize] as char);

            bits = 0;
        }
    }

    hash
}

/// Decodes a geohash to the center of the geographic cell it represents.
fn decode_base32(hash: &str) -> GeoPoint {
    let bbox = decode_bbox(hash);

    GeoPoint {
        lon: f64::midpoint(bbox.min_lon, bbox.max_lon),
        lat: f64::midpoint(bbox.min_lat, bbox.max_lat),
    }
}

/// Decodes a geohash into its geographic bounding box.
fn decode_bbox(hash: &str) -> BoundingBox {
    let mut lon_min = -180.0;
    let mut lon_max = 180.0;
    let mut lat_min = -90.0;
    let mut lat_max = 90.0;
    let mut bit_index = 0;

    for ch in hash.chars() {
        let idx = BASE32_REV[ch as usize];

        if idx < 0 {
            break;
        }

        for i in 0..5 {
            let bit = (idx >> (4 - i)) & 1;
            let is_lon = bit_index % 2 == 0;
            let (min, max) = if is_lon {
                (&mut lon_min, &mut lon_max)
            } else {
                (&mut lat_min, &mut lat_max)
            };
            let mid = f64::midpoint(*min, *max);

            if bit == 1 {
                *min = mid;
            } else {
                *max = mid;
            }

            bit_index += 1;
        }
    }

    BoundingBox {
        min_lon: lon_min,
        max_lon: lon_max,
        min_lat: lat_min,
        max_lat: lat_max,
    }
}

/// Builds a lookup table mapping ASCII geohash characters to base32 values.
const fn build_base32_rev() -> [i8; 128] {
    let mut table = [-1i8; 128];
    let alphabet = b"0123456789bcdefghjkmnpqrstuvwxyz";

    let mut i = 0;

    while i < alphabet.len() {
        let c = alphabet[i] as usize;

        table[c] = i as i8;
        table[(alphabet[i] & !0x20) as usize] = i as i8; // верхний регистр

        i += 1;
    }

    table
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_encode_decode_roundtrip() {
        let point = GeoPoint {
            lon: 13.361_389,
            lat: 38.115_556,
        };
        let gh = Geohash::encode(point, GeohashPrecision::High);
        let decoded = gh.decode();

        // Точность ~153м для 7 символов
        assert!((point.lon - decoded.lon).abs() < 0.01);
        assert!((point.lat - decoded.lat).abs() < 0.01);
    }

    #[test]
    fn test_precision_selection() {
        assert_eq!(GeohashPrecision::from_radius(100.0), GeohashPrecision::High,);
        assert_eq!(GeohashPrecision::from_radius(5000.0), GeohashPrecision::Low);
    }

    #[test]
    fn test_neighbors() {
        let gh = Geohash::encode(GeoPoint { lon: 0.0, lat: 0.0 }, GeohashPrecision::Medium);
        let neighbors = gh.all_neighbors();

        assert_eq!(neighbors.len(), 4);

        // Все соседи должны быть уникальными
        let unique: std::collections::HashSet<_> = neighbors.iter().map(|n| &n.hash).collect();

        assert_eq!(unique.len(), 4);
    }

    #[test]
    fn test_parent_child() {
        let gh = Geohash::encode(
            GeoPoint {
                lon: 13.4,
                lat: 52.5,
            },
            GeohashPrecision::High,
        );
        let parent = gh.parent().unwrap();

        assert_eq!(parent.precision(), gh.precision() - 1);
        assert!(gh.has_prefix(parent.as_str()));

        let children = parent.children();

        assert_eq!(children.len(), 32);
        assert!(children.iter().any(|c| c.hash == gh.hash));
    }

    #[test]
    fn test_bbox_ranges() {
        let bbox = BoundingBox::new(-0.5, 0.5, -0.5, 0.5);
        let ranges = geohash_ranges_for_bbox(&bbox, GeohashPrecision::Medium);

        assert_ne!(ranges, [] as [std::string::String; 0]);
    }

    #[test]
    fn test_neighbor_cardinal_directions() {
        let gh = Geohash::encode(GeoPoint { lon: 0.0, lat: 0.0 }, GeohashPrecision::Medium);
        let north = gh.neighbor(Direction::North);
        let south = gh.neighbor(Direction::South);
        let east = gh.neighbor(Direction::East);
        let west = gh.neighbor(Direction::West);

        // North должен быть севернее
        assert!(north.decode().lat > gh.decode().lat);
        // South должен быть южнее
        assert!(south.decode().lat < gh.decode().lat);
        // East должен быть восточнее
        assert!(east.decode().lon > gh.decode().lon);
        // West должен быть западнее
        assert!(west.decode().lon < gh.decode().lon);
    }

    #[test]
    fn test_prefix_matching() {
        let gh1 = Geohash::encode(
            GeoPoint {
                lon: 13.4,
                lat: 52.5,
            },
            GeohashPrecision::High,
        );
        let gh2 = Geohash::encode(
            GeoPoint {
                lon: 13.41,
                lat: 52.51,
            },
            GeohashPrecision::High,
        );
        let prefix = gh1.prefix(5);

        assert!(gh1.has_prefix(&prefix));

        // Близкие точки должны иметь общий префикс
        let common_len = gh1
            .as_str()
            .chars()
            .zip(gh2.as_str().chars())
            .take_while(|(a, b)| a == b)
            .count();

        assert!(common_len >= 4);
    }

    #[test]
    fn test_cell_size() {
        assert!(GeohashPrecision::VeryLow.cell_size_meters() > 10_000.0);
        assert!(GeohashPrecision::UltraPrecise.cell_size_meters() < 0.1);
    }
}
