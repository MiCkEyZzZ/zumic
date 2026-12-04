//! Geospatial data structures.
//!
//! Re-exports the geographic set, geohash helpers, and R-tree spatial index,
//! and exposes module-level version and statistics helpers.

pub mod geo_base;
pub mod geo_distance;
pub mod geo_hash;
pub mod geo_rtree;

pub use geo_base::*;
pub use geo_hash::*;
pub use geo_rtree::*;

/// Version string for the geospatial module.
pub const GEO_VERSION: &str = "0.2.0";

/// Aggregated statistics describing a [`GeoSet`] and its indexes.
#[derive(Debug, Clone)]
pub struct GeoModuleStats {
    /// Number of points stored in the set.
    pub point_count: usize,

    /// Structural statistics for the R-tree index.
    pub rtree_stats: TreeStats,

    /// Statistics for the geohash bucket index.
    pub geohash_stats: GeohashStats,

    /// Version string of the geospatial module.
    pub version: String,
}

impl GeoSet {
    /// Returns aggregated module statistics for this set.
    #[must_use]
    pub fn module_stats(&self) -> GeoModuleStats {
        GeoModuleStats {
            point_count: self.len(),
            rtree_stats: self.index_stats(),
            geohash_stats: self.geohash_stats(),
            version: GEO_VERSION.to_string(),
        }
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::geo_distance::{DistanceMethod, DistanceUnit, Ellipsoid};

    #[allow(unused_variables)]
    #[test]
    fn test_module_exports() {
        // Проверяем, что все основные типы доступны
        let _gs = GeoSet::new();
        let point = GeoPoint { lon: 0.0, lat: 0.0 };
        let _gh = Geohash::encode(point, GeohashPrecision::High);
        let _bbox = BoundingBox::new(-1.0, 1.0, -1.0, 1.0);
        let _rtree = RTree::new();
        let method = DistanceMethod::Vincenty;
        let unit = DistanceUnit::Kilometers;
        let ellipsoid = Ellipsoid::WGS84;
    }

    #[test]
    fn test_version_tracking() {
        let gs = GeoSet::new();
        let stats = gs.module_stats();

        assert_eq!(stats.version, "0.2.0");
    }
}
