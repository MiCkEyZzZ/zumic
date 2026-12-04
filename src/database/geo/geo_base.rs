//! Core geospatial types and the [`GeoSet`] collection.
//!
//! Provides geographic points and entries, radius and bounding-box query
//! options, and a named member set backed by both an R-tree and geohash
//! buckets.

use std::collections::HashMap;

use crate::database::{
    geo_distance::{calculate_distance, haversine_dist, DistanceMethod, DistanceUnit},
    geohash_ranges_for_bbox, BoundingBox, Geohash, GeohashPrecision, RTree, TreeStats,
};

/// A geographic coordinate represented by longitude and latitude in degrees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GeoPoint {
    /// Longitude in degrees, in the inclusive range `-180.0..=180.0`
    pub lon: f64,

    /// Latitude in degrees, in the inclusive range `-90.0..=90.0`
    pub lat: f64,
}

/// A named geographic entry containing its coordinates and encoded spatial
/// score.
#[derive(Debug, Clone, PartialEq)]
pub struct GeoEntry {
    /// Unique member name within the set
    pub member: String,

    /// Geographic coordinates of the member
    pub point: GeoPoint,

    /// 52-bit interleaved longitude/latitude hash used as the spatial score
    pub score: u64, // 52-битный interleaved hash
}

/// Configuration options for radius queries.
#[derive(Debug, Clone)]
pub struct RadiusOptions {
    /// Whether to use geohash buckets to obtain candidate members
    pub use_geohash: bool,

    /// Geohash precision to use; when `None`, precision is selected from the
    /// radius
    pub geohash_precision: Option<GeohashPrecision>,

    /// Whether to include the eight neighboring geohash cells
    pub include_neighbors: bool,
}

/// A collection of named geographic points with an R-tree spatial index.
#[derive(Debug)]
pub struct GeoSet {
    /// R-tree spatial index used for spatial queries
    rtree: RTree,
    /// Hash map providing direct lookup by member name
    member_index: HashMap<String, GeoPoint>,

    /// Geohash buckets used for approximate candidate filtering
    geohash_index: HashMap<String, Vec<String>>,

    /// Indicates whether the spatial indexes need to be rebuilt
    needs_rebuild: bool,
}

/// Summary statistics for the geohash bucket index.
#[derive(Debug, Clone, Copy)]
pub struct GeohashStats {
    /// Number of non-empty geohash buckets
    pub bucket_count: usize,

    /// Total number of member references across all buckets
    pub total_members: usize,

    /// Mean number of members per bucket, or `0.0` when there are no buckets
    pub avg_bucket_size: f64,

    /// Largest number of members stored in a single bucket
    pub max_bucket_size: usize,
}

impl GeoSet {
    /// Creates an empty geographic set.
    #[must_use]
    pub fn new() -> Self {
        Self {
            rtree: RTree::new(),
            member_index: HashMap::new(),
            geohash_index: HashMap::new(),
            needs_rebuild: false,
        }
    }

    /// Creates a geographic set from entries using R-tree bulk loading.
    #[must_use]
    pub fn from_entries(entries: Vec<GeoEntry>) -> Self {
        let mut member_index = HashMap::with_capacity(entries.len());
        let mut geohash_index: HashMap<String, Vec<String>> = HashMap::new();

        for entry in &entries {
            member_index.insert(entry.member.clone(), entry.point);

            // индексируемый по геохешу (точность 7 для баланса)
            let gh = Geohash::encode(entry.point, GeohashPrecision::High);

            geohash_index
                .entry(gh.as_str().to_string())
                .or_default()
                .push(entry.member.clone());
        }

        let rtree = RTree::bulk_load(entries);

        Self {
            rtree,
            member_index,
            geohash_index,
            needs_rebuild: false,
        }
    }

    /// Adds a member or updates the coordinates of an existing member.
    pub fn add(
        &mut self,
        member: String,
        lon: f64,
        lat: f64,
    ) {
        if !Self::validate_coords(lon, lat) {
            return;
        }

        let point = GeoPoint { lon, lat };
        let score = encode_geohash_bits(lon, lat);

        // Проверяем, нужна ли пересборка
        if let Some(old_point) = self.member_index.insert(member.clone(), point) {
            if old_point != point {
                self.needs_rebuild = true;
            }
        } else {
            // Новая точка - добавляем в geohash_index
            let gh = Geohash::encode(point, GeohashPrecision::High);

            self.geohash_index
                .entry(gh.as_str().to_string())
                .or_default()
                .push(member.clone());
        }

        // Вставка в R-tree
        self.rtree.insert(GeoEntry {
            member,
            point,
            score,
        });
    }

    /// Checks whether longitude and latitude are within their valid ranges.
    fn validate_coords(
        lon: f64,
        lat: f64,
    ) -> bool {
        (-180.0..=180.0).contains(&lon) && (-90.0..=90.0).contains(&lat)
    }

    /// Returns the coordinates associated with a member name.
    #[must_use]
    pub fn get(
        &self,
        member: &str,
    ) -> Option<GeoPoint> {
        self.member_index.get(member).copied()
    }

    /// Encodes a member's coordinates as a geohash.
    #[must_use]
    pub fn get_geohash(
        &self,
        member: &str,
        precision: GeohashPrecision,
    ) -> Option<Geohash> {
        self.get(member).map(|p| Geohash::encode(p, precision))
    }

    /// Calculates the distance between two members using the Haversine method.
    #[must_use]
    pub fn dist(
        &self,
        m1: &str,
        m2: &str,
    ) -> Option<f64> {
        self.dist_with_method(m1, m2, DistanceMethod::Haversine)
    }

    /// Calculates the distance between two members using the specified method.
    #[must_use]
    pub fn dist_with_method(
        &self,
        m1: &str,
        m2: &str,
        method: DistanceMethod,
    ) -> Option<f64> {
        let p1 = self.get(m1)?;
        let p2 = self.get(m2)?;

        Some(calculate_distance(p1, p2, method).distance_m)
    }

    /// Calculates the distance between two members and converts it to the
    /// requested unit.
    #[must_use]
    pub fn dist_in_units(
        &self,
        m1: &str,
        m2: &str,
        method: DistanceMethod,
        unit: DistanceUnit,
    ) -> Option<f64> {
        let dist_m = self.dist_with_method(m1, m2, method)?;

        Some(unit.convert_from_meters(dist_m))
    }

    /// Finds all members within a radius of a query coordinate.
    pub fn radius(
        &mut self,
        lon: f64,
        lat: f64,
        radius_m: f64,
    ) -> Vec<(String, f64)> {
        self.radius_with_options(lon, lat, radius_m, RadiusOptions::default())
    }

    /// Finds members within a radius using the configured candidate index.
    pub fn radius_with_options(
        &mut self,
        lon: f64,
        lat: f64,
        radius_m: f64,
        options: RadiusOptions,
    ) -> Vec<(String, f64)> {
        if !Self::validate_coords(lon, lat) {
            return Vec::new();
        }

        // Пересобираем индекс
        if self.needs_rebuild {
            self.rebuild_index();
        }

        let center = GeoPoint { lon, lat };

        // Если включена фильтрация геохеша
        if options.use_geohash {
            return self.radius_with_geohash(center, radius_m, options);
        }

        // В качестве резервного варианта используется только R-дерево
        let bbox = Self::radius_to_bbox(center, radius_m);
        let candidates = self.rtree.range_query(&bbox);

        candidates
            .into_iter()
            .filter_map(|entry| {
                let dist = haversine_distance(center, entry.point);
                if dist <= radius_m {
                    Some((entry.member, dist))
                } else {
                    None
                }
            })
            .collect()
    }

    /// Finds members within a radius using a configurable distance method and
    /// unit.
    pub fn radius_with_method(
        &mut self,
        lon: f64,
        lat: f64,
        radius: f64,
        radius_unit: DistanceUnit,
        options: RadiusOptions,
        method: DistanceMethod,
    ) -> Vec<(String, f64)> {
        if !Self::validate_coords(lon, lat) {
            return Vec::new();
        }

        if self.needs_rebuild {
            self.rebuild_index();
        }

        let center = GeoPoint { lon, lat };
        let radius_m = radius_unit.convert_to_meters(radius);
        let use_geohash = options.use_geohash;

        // Используем geohash или R-tree фильтрацию
        let candidates = if use_geohash {
            self.radius_candidates_geohash(center, radius_m, options)
        } else {
            let bbox = Self::radius_to_bbox(center, radius_m);

            self.rtree.range_query(&bbox)
        };

        // Точная фильтрация с выбранным методом
        candidates
            .into_iter()
            .filter_map(|entry| {
                let point = if use_geohash {
                    self.member_index.get(&entry.member)?
                } else {
                    &entry.point
                };

                let dist = calculate_distance(center, *point, method).distance_m;

                if dist <= radius_m {
                    Some((entry.member.clone(), dist))
                } else {
                    None
                }
            })
            .collect()
    }

    /// Returns members whose coordinates fall within a bounding box.
    #[must_use]
    pub fn bbox_query(
        &self,
        bbox: &BoundingBox,
    ) -> Vec<String> {
        // используем диапазоны геохешей для оптимизации
        let precision = GeohashPrecision::Medium;
        let ranges = geohash_ranges_for_bbox(bbox, precision);

        let mut results = Vec::new();

        for range_prefix in ranges {
            // ищем все ячейки с этим префиксом
            for (gh, members) in &self.geohash_index {
                if gh.starts_with(&range_prefix) {
                    for member in members {
                        if let Some(point) = self.member_index.get(member) {
                            if bbox.contains_point(*point) {
                                results.push(member.clone());
                            }
                        }
                    }
                }
            }
        }

        results
    }

    /// Finds the `k` nearest members to a query coordinate.
    #[must_use]
    pub fn nearest(
        &self,
        lon: f64,
        lat: f64,
        k: usize,
    ) -> Vec<(String, f64)> {
        if !Self::validate_coords(lon, lat) || k == 0 {
            return Vec::new();
        }

        let point = GeoPoint { lon, lat };

        self.rtree
            .knn(point, k)
            .into_iter()
            .map(|(entry, dist)| (entry.member.clone(), dist))
            .collect()
    }

    /// Finds the `k` nearest neighbors of an existing member, excluding that
    /// member.
    #[must_use]
    pub fn nearest_by_member(
        &self,
        member: &str,
        k: usize,
    ) -> Option<Vec<(String, f64)>> {
        let point = self.get(member)?;
        let mut results = self.nearest(point.lon, point.lat, k + 1);

        // Удаляем сам member из результатов
        results.retain(|(m, _)| m != member);
        results.truncate(k);

        Some(results)
    }

    /// Finds nearby candidates and ranks them using the specified distance
    /// method.
    ///
    /// # Panics
    #[must_use]
    pub fn nearest_with_method(
        &self,
        lon: f64,
        lat: f64,
        k: usize,
        method: DistanceMethod,
    ) -> Vec<(String, f64)> {
        if !Self::validate_coords(lon, lat) || k == 0 {
            return Vec::new();
        }

        let point = GeoPoint { lon, lat };
        // Используем R-дерево для получения кандидатов (с запасом)
        let candidates = self.rtree.knn(point, k * 2);
        // Пересчитываем расстояние с выбранным методом
        let mut results: Vec<(String, f64)> = candidates
            .into_iter()
            .map(|(entry, _)| {
                let dist = calculate_distance(point, entry.point, method).distance_m;
                (entry.member, dist)
            })
            .collect();

        // Сортируем и берём top k
        results.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap());
        results.truncate(k);
        results
    }

    #[allow(clippy::needless_pass_by_value)]
    /// Performs a radius query using geohash buckets and Haversine distance.
    fn radius_with_geohash(
        &self,
        center: GeoPoint,
        radius_m: f64,
        options: RadiusOptions,
    ) -> Vec<(String, f64)> {
        // выбираем оптимальную точность
        let precision = options
            .geohash_precision
            .unwrap_or_else(|| GeohashPrecision::from_radius(radius_m));
        let center_gh = Geohash::encode(center, precision);
        // собираем кандидатов из центраьной ячейки
        let mut candidate_members = Vec::new();

        if let Some(members) = self.geohash_index.get(center_gh.as_str()) {
            candidate_members.extend(members.iter().cloned());
        }

        // если нужно, добавляем соседние ячейки
        if options.include_neighbors {
            for neighbor in center_gh.all_neighbors() {
                if let Some(members) = self.geohash_index.get(neighbor.as_str()) {
                    candidate_members.extend(members.iter().cloned());
                }
            }
        }

        // точная фильтрация с использованием формулы гаверсинусов
        candidate_members
            .into_iter()
            .filter_map(|member| {
                let point = self.member_index.get(&member)?;
                let dist = haversine_distance(center, *point);
                if dist <= radius_m {
                    Some((member, dist))
                } else {
                    None
                }
            })
            .collect()
    }

    #[allow(clippy::needless_pass_by_value)]
    /// Collects candidate entries for a radius query using geohash buckets.
    fn radius_candidates_geohash(
        &self,
        center: GeoPoint,
        radius_m: f64,
        options: RadiusOptions,
    ) -> Vec<GeoEntry> {
        let precision = options
            .geohash_precision
            .unwrap_or_else(|| GeohashPrecision::from_radius(radius_m));
        let center_gh = Geohash::encode(center, precision);
        let mut cadidate_members = Vec::new();

        if let Some(members) = self.geohash_index.get(center_gh.as_str()) {
            cadidate_members.extend(members.iter().cloned());
        }

        if options.include_neighbors {
            for neighbor in center_gh.all_neighbors() {
                if let Some(members) = self.geohash_index.get(neighbor.as_str()) {
                    cadidate_members.extend(members.iter().cloned());
                }
            }
        }

        // Конвертирует member в GeoEntry
        cadidate_members
            .into_iter()
            .filter_map(|member| {
                let point = *self.member_index.get(&member)?;

                Some(GeoEntry {
                    member,
                    point,
                    score: 0,
                })
            })
            .collect()
    }

    /// Approximates a radius with a geographic bounding box.
    fn radius_to_bbox(
        center: GeoPoint,
        radius_m: f64,
    ) -> BoundingBox {
        // Примерное преобразование: 1 градус ≈ 111km на экваторе
        let lat_delta = radius_m / 111_000.0;
        let lon_delta = radius_m / (111_000.0 * center.lat.to_radians().cos().abs().max(0.01));

        BoundingBox::new(
            (center.lon - lon_delta).max(-180.0),
            (center.lon + lon_delta).min(180.0),
            (center.lat - lat_delta).max(-90.0),
            (center.lat + lat_delta).min(90.0),
        )
    }

    /// Rebuilds the R-tree and geohash indexes when updates have made them
    /// stale.
    pub fn rebuild_index(&mut self) {
        if !self.needs_rebuild {
            return;
        }

        let entries: Vec<GeoEntry> = self
            .member_index
            .iter()
            .map(|(member, point)| GeoEntry {
                member: member.clone(),
                point: *point,
                score: encode_geohash_bits(point.lon, point.lat),
            })
            .collect();

        // Пересобираем индекс геохеша
        self.geohash_index.clear();

        for entry in &entries {
            let gh = Geohash::encode(entry.point, GeohashPrecision::High);

            self.geohash_index
                .entry(gh.as_str().to_string())
                .or_default()
                .push(entry.member.clone());
        }

        self.rtree = RTree::bulk_load(entries);
        self.needs_rebuild = false;
    }

    /// Returns an iterator over all members and their coordinates.
    pub fn iter(&self) -> impl Iterator<Item = (&String, &GeoPoint)> {
        self.member_index.iter()
    }

    /// Returns the number of members in the set.
    #[must_use]
    pub fn len(&self) -> usize {
        self.member_index.len()
    }

    /// Returns whether the set contains no members.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.member_index.is_empty()
    }

    /// Returns statistics for the R-tree index.
    #[must_use]
    pub fn index_stats(&self) -> TreeStats {
        self.rtree.stats()
    }

    /// Returns statistics for the geohash bucket index.
    #[must_use]
    pub fn geohash_stats(&self) -> GeohashStats {
        let bucket_count = self.geohash_index.len();
        let total_members: usize = self.geohash_index.values().map(Vec::len).sum();
        let avg_bucket_size = if bucket_count > 0 {
            total_members as f64 / bucket_count as f64
        } else {
            0.0
        };

        let max_bucket_size = self.geohash_index.values().map(Vec::len).max().unwrap_or(0);

        GeohashStats {
            bucket_count,
            total_members,
            avg_bucket_size,
            max_bucket_size,
        }
    }
}

impl Default for GeoSet {
    /// Creates an empty geographic set.
    fn default() -> Self {
        Self::new()
    }
}

impl Default for RadiusOptions {
    /// Returns the default radius-query configuration.
    fn default() -> Self {
        Self {
            use_geohash: true,
            geohash_precision: None,
            include_neighbors: true,
        }
    }
}

/// Narrows a numeric interval and returns the corresponding geohash bit.
fn refine_bit(
    v: f64,
    min: &mut f64,
    max: &mut f64,
) -> u64 {
    let mid = f64::midpoint(*min, *max);

    if v >= mid {
        *min = mid;
        1
    } else {
        *max = mid;
        0
    }
}

/// Encodes longitude and latitude into a 52-bit interleaved geohash value.
fn encode_geohash_bits(
    lon: f64,
    lat: f64,
) -> u64 {
    let mut lon_min = -180.0;
    let mut lon_max = 180.0;
    let mut lat_min = -90.0;
    let mut lat_max = 90.0;
    let mut hash = 0u64;

    for _ in 0..26 {
        hash = (hash << 1) | refine_bit(lon, &mut lon_min, &mut lon_max);
        hash = (hash << 1) | refine_bit(lat, &mut lat_min, &mut lat_max);
    }

    hash
}

/// Decodes a 52-bit interleaved geohash into the center of its coordinate cell.
#[allow(dead_code)]
fn decode_geohash_bits(hash: u64) -> (f64, f64) {
    let mut lon_min = -180.0;
    let mut lon_max = 180.0;
    let mut lat_min = -90.0;
    let mut lat_max = 90.0;

    for i in 0..26 {
        let bit_idx = 2 * (25 - i);
        let bit_lon = (hash >> (bit_idx + 1)) & 1;
        let bit_lat = (hash >> bit_idx) & 1;
        let mid_lon = f64::midpoint(lon_min, lon_max);

        if bit_lon == 1 {
            lon_min = mid_lon;
        } else {
            lon_max = mid_lon;
        }

        let mid_lat = f64::midpoint(lat_min, lat_max);

        if bit_lat == 1 {
            lat_min = mid_lat;
        } else {
            lat_max = mid_lat;
        }
    }

    (
        f64::midpoint(lon_min, lon_max),
        f64::midpoint(lat_min, lat_max),
    )
}

/// Calculates the spherical distance between two points using the Haversine
/// formula.
#[must_use]
pub fn haversine_distance(
    p1: GeoPoint,
    p2: GeoPoint,
) -> f64 {
    haversine_dist(p1, p2)
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_refine_bit() {
        let mut min = 0.0;
        let mut max = 100.0;
        let b = refine_bit(75.0, &mut min, &mut max);

        assert_eq!(b, 1);
        assert!((min - 50.0).abs() < 1e-9 && (max - 100.0).abs() < 1e-9);
    }

    #[test]
    fn test_encode_decode_roundtrip() {
        let lon = 13.361_389;
        let lat = 38.115_556;
        let hash = encode_geohash_bits(lon, lat);
        let (lon2, lat2) = decode_geohash_bits(hash);

        assert!((lon - lon2).abs() < 1e-3);
        assert!((lat - lat2).abs() < 1e-3);
    }

    #[test]
    fn test_haversine_distance() {
        let p1 = GeoPoint { lon: 0.0, lat: 0.0 };
        let p2 = GeoPoint { lon: 0.0, lat: 1.0 };
        let d = haversine_distance(p1, p2);

        assert!((d - 111_195.0).abs() < 100.0);
    }

    #[test]
    fn test_add_get_with_rtree() {
        let mut gs = GeoSet::new();

        gs.add("A".to_string(), 10.0, 20.0);
        gs.add("B".to_string(), -5.5, 42.1);

        assert_eq!(
            gs.get("A").unwrap(),
            GeoPoint {
                lon: 10.0,
                lat: 20.0
            }
        );
        assert_eq!(
            gs.get("B").unwrap(),
            GeoPoint {
                lon: -5.5,
                lat: 42.1
            }
        );
        assert!(gs.get("C").is_none());
    }

    #[test]
    fn test_dist_method() {
        let mut gs = GeoSet::new();

        gs.add("X".into(), 0.0, 0.0);
        gs.add("Y".into(), 0.0, 1.0);

        let d = gs.dist("X", "Y").unwrap();

        assert!((d - 111_195.0).abs() < 100.0);
        assert!(gs.dist("X", "Z").is_none());
    }

    #[test]
    fn test_radius_with_rtree() {
        let mut gs = GeoSet::new();

        gs.add("near".into(), 0.1, 0.0);
        gs.add("far".into(), 1.0, 0.0);

        let opts = RadiusOptions {
            use_geohash: false,
            geohash_precision: None,
            include_neighbors: false,
        };

        let res = gs.radius_with_options(0.0, 0.0, 20_000.0, opts);

        assert_eq!(res.len(), 1);
        assert_eq!(res[0].0, "near");
    }

    #[test]
    fn test_nearest_neighbors() {
        let mut gs = GeoSet::new();

        gs.add("A".to_string(), 0.0, 0.0);
        gs.add("B".to_string(), 0.1, 0.0);
        gs.add("C".to_string(), 0.2, 0.0);
        gs.add("D".to_string(), 1.0, 0.0);

        let results = gs.nearest(0.0, 0.0, 2);

        assert_eq!(results.len(), 2);
        assert_eq!(results[0].0, "A");
        assert_eq!(results[1].0, "B");
    }

    #[test]
    fn test_bulk_load_performance() {
        let entries: Vec<GeoEntry> = (0..1000)
            .map(|i| {
                let lon = f64::from(i % 100) * 0.1;
                let lat = f64::from(i / 100) * 0.1;

                GeoEntry {
                    member: format!("P{i}"),
                    point: GeoPoint { lon, lat },
                    score: encode_geohash_bits(lon, lat),
                }
            })
            .collect();
        let gs = GeoSet::from_entries(entries);

        assert_eq!(gs.len(), 1000);

        let stats = gs.index_stats();

        assert!(stats.depth < 10);
    }

    #[test]
    fn test_coordinate_validation() {
        let mut gs = GeoSet::new();

        gs.add("valid".into(), 0.0, 0.0);

        assert!(gs.get("valid").is_some());

        let initial_len = gs.len();

        gs.add("invalid_lon".into(), 200.0, 0.0);
        gs.add("invalid_lat".into(), 0.0, 100.0);

        assert_eq!(gs.len(), initial_len);
    }

    #[test]
    fn test_index_rebuild() {
        let mut gs = GeoSet::new();

        gs.add("A".into(), 0.0, 0.0);
        gs.add("A".into(), 1.0, 1.0);

        assert!(gs.needs_rebuild);

        gs.rebuild_index();

        assert!(!gs.needs_rebuild);
    }

    #[test]
    fn test_geohash_integration() {
        let mut gs = GeoSet::new();

        gs.add("A".to_string(), 10.0, 20.0);
        gs.add("B".to_string(), 10.1, 20.1);

        let gh = gs.get_geohash("A", GeohashPrecision::High).unwrap();

        assert_eq!(gh.precision(), 7);
    }

    #[test]
    fn test_radius_with_geohash_filter() {
        let mut gs = GeoSet::new();

        for i in 0..100 {
            let lon = f64::from(i % 10) * 0.01;
            let lat = f64::from(i % 10) * 0.01;

            gs.add(format!("P{i}"), lon, lat);
        }

        let opts = RadiusOptions {
            use_geohash: true,
            geohash_precision: Some(GeohashPrecision::High),
            include_neighbors: true,
        };
        let results = gs.radius_with_options(0.0, 0.0, 5000.0, opts);

        assert_ne!(results, [] as [(std::string::String, f64); 0]);
    }

    #[test]
    fn test_bbox_query() {
        let mut gs = GeoSet::new();

        gs.add("A".to_string(), 0.0, 0.0);
        gs.add("B".to_string(), 1.0, 1.0);
        gs.add("C".to_string(), 5.0, 5.0);

        let bbox = BoundingBox::new(-0.5, 1.5, -0.5, 1.5);
        let results = gs.bbox_query(&bbox);

        assert_eq!(results.len(), 2);
    }

    #[test]
    fn test_geohash_stats() {
        let mut gs = GeoSet::new();

        for i in 0..50 {
            gs.add(format!("P{i}"), f64::from(i) * 0.1, 0.0);
        }

        let stats = gs.geohash_stats();

        assert!(stats.bucket_count > 0);
        assert_eq!(stats.total_members, 50);
        assert!(stats.avg_bucket_size > 0.0);
    }

    #[test]
    fn test_radius_comparison() {
        let mut gs = GeoSet::new();

        for i in 0..1000 {
            let lon = f64::from(i % 100) * 0.01;
            let lat = f64::from(i / 100) * 0.01;

            gs.add(format!("P{i}"), lon, lat);
        }

        // C geohash filtering
        let opts_gh = RadiusOptions {
            use_geohash: true,
            geohash_precision: Some(GeohashPrecision::High),
            include_neighbors: true,
        };
        let results_gh = gs.radius_with_options(0.5, 0.5, 5000.0, opts_gh);
        // без geohash (только R-tree)
        let opts_rtree = RadiusOptions {
            use_geohash: false,
            geohash_precision: None,
            include_neighbors: false,
        };
        let results_rtree = gs.radius_with_options(0.5, 0.3, 5000.0, opts_rtree);

        // результаты должны быть одинаковыми
        assert_eq!(results_gh.len(), results_rtree.len());
    }

    #[test]
    fn test_dist_with_different_methods() {
        let mut gs = GeoSet::new();

        gs.add("A".into(), 0.0, 0.0);
        gs.add("B".into(), 1.0, 0.0);

        let haversine = gs
            .dist_with_method("A", "B", DistanceMethod::Haversine)
            .unwrap();
        let vincenty = gs
            .dist_with_method("A", "B", DistanceMethod::Vincenty)
            .unwrap();
        // Vincenty точнее, но оба должны быть одного порядка
        let diff = (haversine - vincenty).abs();

        assert!(diff < 300.0, "diff={diff}m");
        assert!(vincenty > 0.0);
    }

    #[test]
    fn test_dist_in_units() {
        let mut gs = GeoSet::new();

        gs.add("X".into(), 0.0, 0.0);
        gs.add("Y".into(), 0.0, 1.0); // ~111км

        let meters = gs
            .dist_in_units("X", "Y", DistanceMethod::Haversine, DistanceUnit::Meters)
            .unwrap();
        let km = gs
            .dist_in_units(
                "X",
                "Y",
                DistanceMethod::Haversine,
                DistanceUnit::Kilometers,
            )
            .unwrap();

        assert!((km * 1000.0 - meters).abs() < 0.1);
        assert!((km - 111.0).abs() < 0.5);
    }

    #[test]
    fn test_radius_with_vincenty() {
        let mut gs = GeoSet::new();

        for i in 0..100 {
            let lon = f64::from(i % 10) * 0.01;
            let lat = f64::from(i / 10) * 0.01;

            gs.add(format!("P{i}"), lon, lat);
        }

        let opts = RadiusOptions {
            use_geohash: false,
            geohash_precision: None,
            include_neighbors: false,
        };
        let results = gs.radius_with_method(
            0.0,
            0.0,
            0.5,
            DistanceUnit::Kilometers,
            opts,
            DistanceMethod::Vincenty,
        );

        assert_ne!(results, [] as [(std::string::String, f64); 0]);

        // Все результаты должны быть в пределах 5км
        for (_member, dist) in &results {
            assert!(*dist <= 5000.0);
        }
    }

    #[test]
    fn test_nearest_with_manhattan() {
        let mut gs = GeoSet::new();

        gs.add("A".into(), 0.0, 0.0);
        gs.add("B".into(), 0.1, 0.0);
        gs.add("C".into(), 0.0, 0.1);
        gs.add("D".into(), 1.0, 1.0);

        let results = gs.nearest_with_method(0.0, 0.0, 2, DistanceMethod::Manhattan);

        assert_eq!(results.len(), 2);
        // A должен быть первым (расстояние 0)
        assert_eq!(results[0].0, "A");
    }
}
