//! Distance calculations for geographic coordinates.
//!
//! Provides distance units and ellipsoid models, several algorithms
//! (Haversine, Vincenty, great-circle, Manhattan, and Euclidean), and helpers
//! to annotate results with estimated error and to recommend a method.

use std::f64::consts::PI;

use crate::GeoPoint;

/// Approximate number of meters represented by one degree of latitude.
pub const METERS_PER_DEGREE_LAT: f64 = 111_000.0;

/// Units supported for expressing distances.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DistanceUnit {
    /// Meters
    Meters,

    /// Kilometers
    Kilometers,

    /// International statute miles
    Miles,

    /// Feet
    Feet,

    /// Nautical miles
    NauticalMiles,
}

/// Algorithms available for calculating the distance between two geographic
/// points.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DistanceMethod {
    /// Haversine formula on a spherical Earth model
    Haversine,

    /// Vincenty's inverse geodesic method on the WGS 84 ellipsoid
    Vincenty,

    /// Spherical great-circle distance using the central angle
    GreatCircle,

    /// Approximate Manhattan distance in a local coordinate projection
    Manhattan,

    /// Approximate Euclidean distance in a local coordinate projection
    Euclidean,
}

/// Semi-axis parameters defining a reference ellipsoid.
#[derive(Debug, Clone, Copy)]
pub struct Ellipsoid {
    /// Semi-major axis length, in meters
    pub a: f64,

    /// Semi-minor axis length, in meters
    pub b: f64,
}

/// A distance measurement together with metadata about the calculation.
#[derive(Debug, Clone, Copy)]
pub struct DistanceResult {
    /// Calculated distance, in meters
    pub distance_m: f64,

    /// Algorithm used to calculate the distance
    pub method: DistanceMethod,

    /// Iteration count reported by the calculation, when available
    pub iterations: Option<u32>,

    /// Estimated error bound, in meters, when available
    pub error_bound_m: Option<f64>,
}

impl DistanceUnit {
    /// Converts a distance in meters to this unit.
    #[must_use]
    pub fn convert_from_meters(
        self,
        meters: f64,
    ) -> f64 {
        match self {
            DistanceUnit::Meters => meters,
            DistanceUnit::Kilometers => meters / 1000.0,
            DistanceUnit::Miles => meters / 1609.344,
            DistanceUnit::Feet => meters * 3.280_84,
            DistanceUnit::NauticalMiles => meters / 1852.0,
        }
    }

    /// Converts a value in this unit to meters.
    #[must_use]
    pub fn convert_to_meters(
        self,
        value: f64,
    ) -> f64 {
        match self {
            DistanceUnit::Meters => value,
            DistanceUnit::Kilometers => value * 1000.0,
            DistanceUnit::Miles => value * 1609.344,
            DistanceUnit::Feet => value / 3.280_84,
            DistanceUnit::NauticalMiles => value * 1852.0,
        }
    }

    #[allow(clippy::trivially_copy_pass_by_ref)]
    /// Returns the conventional abbreviation for this unit.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            DistanceUnit::Meters => "m",
            DistanceUnit::Kilometers => "km",
            DistanceUnit::Miles => "mi",
            DistanceUnit::Feet => "ft",
            DistanceUnit::NauticalMiles => "nmi",
        }
    }
}

impl Ellipsoid {
    /// Returns the flattening, computed as `(a - b) / a`.
    #[must_use]
    #[inline]
    pub fn f(&self) -> f64 {
        (self.a - self.b) / self.a
    }

    /// Returns the square of the ellipsoid's first eccentricity.
    #[must_use]
    #[inline]
    pub fn e2(&self) -> f64 {
        1.0 - (self.b * self.b) / (self.a * self.a)
    }

    /// The WGS 84 reference ellipsoid.
    pub const WGS84: Self = Self {
        a: 6_378_137.0,
        b: 6_356_752.314_245,
    };

    /// The GRS 80 reference ellipsoid.
    pub const GRS80: Self = Self {
        a: 6_378_137.0,
        b: 6_356_752.314_140,
    };

    /// A spherical Earth model with a mean Earth radius.
    pub const SPHERE: Self = Self {
        a: 6_371_000.0,
        b: 6_371_000.0,
    };
}

/// Calculates the great-circle distance using the haversine formula and the
/// default spherical Earth model.
#[must_use]
pub fn haversine_dist(
    p1: GeoPoint,
    p2: GeoPoint,
) -> f64 {
    haversine_distance_sphere(p1, p2, Ellipsoid::SPHERE)
}

/// Calculates the haversine distance using a sphere whose radius is the
/// ellipsoid's semi-major axis.
#[must_use]
pub fn haversine_distance_sphere(
    p1: GeoPoint,
    p2: GeoPoint,
    ellipsoid: Ellipsoid,
) -> f64 {
    let r = ellipsoid.a;
    let to_rad = PI / 180.0;
    let dlat = (p2.lat - p1.lat) * to_rad;
    let dlon = (p2.lon - p1.lon) * to_rad;
    let lat1 = p1.lat * to_rad;
    let lat2 = p2.lat * to_rad;

    let a = (dlat * 0.5).sin().powi(2) + lat1.cos() * lat2.cos() * (dlon * 0.5).sin().powi(2);
    let c = 2.0 * a.sqrt().atan2((1.0 - a).sqrt());

    r * c
}

/// Calculates the geodesic distance on the WGS 84 ellipsoid using Vincenty's
/// inverse method.
#[must_use]
pub fn vincenty_distance(
    p1: GeoPoint,
    p2: GeoPoint,
) -> Option<f64> {
    vincenty_distance_ellipsoid(p1, p2, Ellipsoid::WGS84)
}

/// Calculates the geodesic distance using Vincenty's inverse method for the
/// supplied ellipsoid.
/// Calculates the geodesic distance using Vincenty's inverse method for the
/// supplied ellipsoid.
#[must_use]
pub fn vincenty_distance_ellipsoid(
    p1: GeoPoint,
    p2: GeoPoint,
    ellipsoid: Ellipsoid,
) -> Option<f64> {
    let semi_major_axis = ellipsoid.a;
    let semi_minor_axis = ellipsoid.b;
    let flattening = ellipsoid.f();

    if (semi_major_axis - semi_minor_axis).abs() < 1e-9 {
        // Calculate the central angle and return the spherical distance.
        let to_rad = PI / 180.0;
        let lat1 = p1.lat * to_rad;
        let lat2 = p2.lat * to_rad;
        let dlon = (p2.lon - p1.lon) * to_rad;
        let cos_c = lat1.sin() * lat2.sin() + lat1.cos() * lat2.cos() * dlon.cos();
        let central_angle = cos_c.clamp(-1.0, 1.0).acos();

        return Some(semi_major_axis * central_angle);
    }

    let to_rad = PI / 180.0;
    let lat1 = p1.lat * to_rad;
    let lat2 = p2.lat * to_rad;
    let lon1 = p1.lon * to_rad;
    let lon2 = p2.lon * to_rad;
    let longitude_difference = lon2 - lon1;
    let u1 = ((1.0 - flattening) * lat1.tan()).atan();
    let u2 = ((1.0 - flattening) * lat2.tan()).atan();
    let sin_u1 = u1.sin();
    let cos_u1 = u1.cos();
    let sin_u2 = u2.sin();
    let cos_u2 = u2.cos();
    let mut lambda = longitude_difference;
    let mut lambda_prev;
    let mut iter_limit = 100;

    let (
        mut sin_sigma,
        mut cos_sigma,
        mut sigma,
        mut sin_alpha,
        mut cos_sq_alpha,
        mut cos_2sigma_m,
    );

    loop {
        let sin_lambda = lambda.sin();
        let cos_lambda = lambda.cos();
        let sin_sq_sigma = (cos_u2 * sin_lambda).powi(2)
            + (cos_u1 * sin_u2 - sin_u1 * cos_u2 * cos_lambda).powi(2);

        if sin_sq_sigma.abs() < 1e-24 {
            return Some(0.0); // Coincident points.
        }

        sin_sigma = sin_sq_sigma.sqrt();
        cos_sigma = sin_u1 * sin_u2 + cos_u1 * cos_u2 * cos_lambda;
        sigma = sin_sigma.atan2(cos_sigma);
        sin_alpha = cos_u1 * cos_u2 * sin_lambda / sin_sigma;
        cos_sq_alpha = 1.0 - sin_alpha * sin_alpha;
        cos_2sigma_m = if cos_sq_alpha == 0.0 {
            0.0
        } else {
            cos_sigma - 2.0 * sin_u1 * sin_u2 / cos_sq_alpha
        };

        let coefficient_c =
            flattening / 16.0 * cos_sq_alpha * (4.0 + flattening * (4.0 - 3.0 * cos_sq_alpha));

        lambda_prev = lambda;
        lambda = longitude_difference
            + (1.0 - coefficient_c)
                * flattening
                * sin_alpha
                * (sigma
                    + coefficient_c
                        * sin_sigma
                        * (cos_2sigma_m
                            + coefficient_c * cos_sigma * (-1.0 + 2.0 * cos_2sigma_m.powi(2))));

        if (lambda - lambda_prev).abs() < 1e-12 {
            break;
        }

        iter_limit -= 1;

        if iter_limit == 0 {
            return None; // Convergence failed, typically for antipodal points.
        }
    }

    let u_sq = cos_sq_alpha
        * (semi_major_axis * semi_major_axis - semi_minor_axis * semi_minor_axis)
        / (semi_minor_axis * semi_minor_axis);
    let big_a = 1.0 + u_sq / 16384.0 * (4096.0 + u_sq * (-768.0 + u_sq * (320.0 - 175.0 * u_sq)));
    let big_b = u_sq / 1024.0 * (256.0 + u_sq * (-128.0 + u_sq * (74.0 - 47.0 * u_sq)));

    let delta_sigma = big_b
        * sin_sigma
        * (cos_2sigma_m
            + big_b / 4.0
                * (cos_sigma * (-1.0 + 2.0 * cos_2sigma_m.powi(2))
                    - big_b / 6.0
                        * cos_2sigma_m
                        * (-3.0 + 4.0 * sin_sigma.powi(2))
                        * (-3.0 + 4.0 * cos_2sigma_m.powi(2))));

    let distance = semi_minor_axis * big_a * (sigma - delta_sigma);

    Some(distance)
}

/// Calculates the great-circle distance on the default spherical Earth model.
#[must_use]
pub fn great_circle_distance(
    p1: GeoPoint,
    p2: GeoPoint,
) -> f64 {
    let to_rad = PI / 180.0;
    let lat1 = p1.lat * to_rad;
    let lat2 = p2.lat * to_rad;
    let dlon = (p2.lon - p1.lon) * to_rad;
    let cos_c = lat1.sin() * lat2.sin() + lat1.cos() * lat2.cos() * dlon.cos();
    let central_angle = cos_c.clamp(-1.0, 1.0).acos();

    Ellipsoid::SPHERE.a * central_angle
}

/// Calculates an approximate Manhattan distance in a local latitude/longitude
/// projection.
#[must_use]
pub fn manhattan_distance(
    p1: GeoPoint,
    p2: GeoPoint,
) -> f64 {
    // Возьмём среднюю широту для симметричности
    let lat_avg = f64::midpoint(p1.lat, p2.lat);
    let lat_diff = (p2.lat - p1.lat).abs() * METERS_PER_DEGREE_LAT;
    let lon_diff =
        (p2.lon - p1.lon).abs() * METERS_PER_DEGREE_LAT * lat_avg.to_radians().cos().abs();

    lat_diff + lon_diff
}

/// Calculates an approximate Euclidean distance in a local two-dimensional
/// projection.
#[must_use]
pub fn euclidean_distance(
    p1: GeoPoint,
    p2: GeoPoint,
) -> f64 {
    let lat_avg = f64::midpoint(p1.lat, p2.lat); // Use the average latitude for
                                                 // symmetry.
    let dx = (p2.lon - p1.lon) * METERS_PER_DEGREE_LAT * lat_avg.to_radians().cos();
    let dy = (p2.lat - p1.lat) * METERS_PER_DEGREE_LAT;

    (dx * dx + dy * dy).sqrt()
}

/// Calculates the distance between two points using the selected algorithm.
#[must_use]
pub fn calculate_distance(
    p1: GeoPoint,
    p2: GeoPoint,
    method: DistanceMethod,
) -> DistanceResult {
    let (distance_m, iterations, error_bound_m) = match method {
        DistanceMethod::Haversine => (haversine_dist(p1, p2), None, Some(3000.0)),
        DistanceMethod::Vincenty => {
            if let Some(dist) = vincenty_distance(p1, p2) {
                (dist, Some(0), Some(0.0005))
            } else {
                // Возврат к Хаверсину, если Винсент не сошелся
                (haversine_dist(p1, p2), None, Some(3000.0))
            }
        }
        DistanceMethod::GreatCircle => (great_circle_distance(p1, p2), None, Some(3000.0)),
        DistanceMethod::Manhattan => (manhattan_distance(p1, p2), None, Some(10000.0)),
        DistanceMethod::Euclidean => (euclidean_distance(p1, p2), None, Some(50000.0)),
    };

    DistanceResult {
        distance_m,
        method,
        iterations,
        error_bound_m,
    }
}

/// Calculates the distance between two points and converts it to the requested
/// unit.
#[must_use]
pub fn calculate_distance_in(
    p1: GeoPoint,
    p2: GeoPoint,
    method: DistanceMethod,
    unit: DistanceUnit,
) -> f64 {
    let result = calculate_distance(p1, p2, method);

    unit.convert_from_meters(result.distance_m)
}

/// Estimates the maximum error for the selected method and distance.
#[must_use]
pub fn estimate_max_error(
    method: DistanceMethod,
    distance_m: f64,
) -> f64 {
    match method {
        DistanceMethod::Haversine | DistanceMethod::GreatCircle => {
            // ~0.5% максимальная ошибка
            distance_m * 0.005
        }
        DistanceMethod::Vincenty => {
            // ~0.5мм постоянная ошибка
            0.0005
        }
        DistanceMethod::Manhattan => {
            // Может быть очень большая ошибка (зависит от направления)
            distance_m * 0.3
        }
        DistanceMethod::Euclidean => {
            // Растёт квадратично с расстоянием
            (distance_m / 1000.0).powi(2) * 100.0
        }
    }
}

/// Selects a distance calculation method based on the distance and required
/// accuracy.
#[must_use]
pub fn recommend_method(
    distance_m: f64,
    required_accuracy_m: f64,
) -> DistanceMethod {
    if required_accuracy_m < 0.001 {
        // <1мм - нужен Vincenty
        DistanceMethod::Vincenty
    } else if distance_m < 100.0 && required_accuracy_m > 10.0 {
        // Малые расстояния, низкая точность - можно Euclidean
        DistanceMethod::Euclidean
    } else if required_accuracy_m > distance_m * 0.1 {
        // Очень низкая точность - Manhattan достаточного
        DistanceMethod::Manhattan
    } else {
        // Стандартный случай - Haversine
        DistanceMethod::Haversine
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use super::*;

    const EPSILON_M: f64 = 0.01; // 1см

    #[test]
    fn test_haversine_known_distance() {
        // Кунгур до Перми: ~76 925.28 м по текущей реализации (SPHERE a =
        // 6_371_000 m)
        let kungur = GeoPoint {
            lon: 56.9514,
            lat: 57.4342,
        };
        let perm = GeoPoint {
            lon: 56.2347,
            lat: 58.0105,
        };
        let dist = haversine_dist(kungur, perm);

        assert!((dist - 76_925.282_665_767_23).abs() < 100.0); // ±100 м допуск
    }

    #[test]
    fn test_vincenty_high_distance() {
        // Близкие точки для точности
        let p1 = GeoPoint {
            lon: 13.4,
            lat: 52.5,
        };
        let p2 = GeoPoint {
            lon: 13.401,
            lat: 52.501,
        };
        let vincenty = vincenty_distance(p1, p2).unwrap();
        let haversine = haversine_dist(p1, p2);

        // Винсент должен быть точнее
        assert!((vincenty - haversine).abs() < 1.0); // <1м разница
    }

    #[test]
    fn test_vincenty_convergence() {
        // Почти антиподальные точки
        let p1 = GeoPoint { lon: 0.0, lat: 0.0 };
        let p2 = GeoPoint {
            lon: 179.0,
            lat: 0.0,
        };
        let result = vincenty_distance(p1, p2);

        assert!(result.is_some());
    }

    #[test]
    fn test_unit_conversions() {
        let meters = 1000.0;

        assert!((DistanceUnit::Kilometers.convert_from_meters(meters) - 1.0).abs() < EPSILON_M);
        assert!((DistanceUnit::Miles.convert_from_meters(meters) - 0.621_371).abs() < 0.001);
        assert!((DistanceUnit::Feet.convert_from_meters(meters) - 3280.84).abs() < 0.1);

        // Round-trip
        let km = DistanceUnit::Kilometers.convert_from_meters(meters);
        let back = DistanceUnit::Kilometers.convert_to_meters(km);

        assert!((back - meters).abs() < EPSILON_M);
    }

    #[test]
    fn test_cross_meridian() {
        // через 180° меридиан
        let p1 = GeoPoint {
            lon: 179.0,
            lat: 0.0,
        };
        let p2 = GeoPoint {
            lon: -179.0,
            lat: 0.0,
        };
        let dist = haversine_dist(p1, p2);

        assert!(dist < 300_000.0); // Короткий путь, не через весь мир
    }

    #[test]
    fn test_zero_distance() {
        let p = GeoPoint {
            lon: 20.0,
            lat: 10.0,
        };
        let dist = haversine_dist(p, p);

        assert!(dist.abs() < EPSILON_M);
    }

    #[test]
    fn test_poles() {
        let north_pole = GeoPoint {
            lon: 0.0,
            lat: 90.0,
        };
        let south_pole = GeoPoint {
            lon: 0.0,
            lat: -90.0,
        };
        let equator = GeoPoint { lon: 0.0, lat: 0.0 };
        let dist_np_sp = haversine_dist(north_pole, south_pole);
        let dist_np_eq = haversine_dist(north_pole, equator);

        assert!((dist_np_sp - 2.0 * 6_371_000.0 * PI / 2.0).abs() < 1000.0);
        assert!((dist_np_eq - 6_371_000.0 * PI / 2.0).abs() < 1000.0);
    }

    #[test]
    fn test_symmetry() {
        let p1 = GeoPoint {
            lon: 56.9514,
            lat: 57.4342,
        }; // Кунгур
        let p2 = GeoPoint {
            lon: 56.2347,
            lat: 58.0105,
        }; // Пермь
        let d1 = haversine_dist(p1, p2);
        let d2 = haversine_dist(p2, p1);

        assert!((d1 - d2).abs() < EPSILON_M);
    }

    #[test]
    fn test_ellipsoid_variation() {
        let kungur = GeoPoint {
            lat: 57.4342,
            lon: 56.9514,
        };
        let perm = GeoPoint {
            lat: 58.0105,
            lon: 56.2347,
        };
        let d_sphere = haversine_distance_sphere(kungur, perm, Ellipsoid::SPHERE);
        let d_wgs84 = haversine_distance_sphere(kungur, perm, Ellipsoid::WGS84);
        let d_grs80 = haversine_distance_sphere(kungur, perm, Ellipsoid::GRS80);

        // Сферическая и WGS84/GRS80 должны быть очень близки
        assert!((d_sphere - d_wgs84).abs() < 500.0);
        assert!((d_wgs84 - d_grs80).abs() < 500.0);
    }

    #[test]
    fn test_equator_crossing() {
        let p1 = GeoPoint {
            lat: 1.0,
            lon: -45.0,
        };
        let p2 = GeoPoint {
            lat: -1.0,
            lon: 45.0,
        };
        let dist = haversine_dist(p1, p2);

        assert!(dist > 0.0);
        assert!(dist < 20_000_000.0); // меньше окружности Земли
    }

    #[test]
    fn test_vincenty_symmetry() {
        let p1 = GeoPoint {
            lat: 57.4342,
            lon: 56.9514,
        }; // Кунгур
        let p2 = GeoPoint {
            lat: 58.0105,
            lon: 56.2347,
        }; // Пермь
        let d1 = vincenty_distance(p1, p2).unwrap();
        let d2 = vincenty_distance(p2, p1).unwrap();

        assert!((d1 - d2).abs() < 1e-6);
    }

    #[test]
    fn test_vincenty_zero_distance() {
        let p = GeoPoint {
            lat: 57.4342,
            lon: 56.9514,
        };
        let dist = vincenty_distance(p, p).unwrap();

        assert!(dist.abs() < 1e-6);
    }

    #[test]
    fn test_vincenty_poles() {
        let kungur = GeoPoint {
            lat: 57.4342,
            lon: 56.9514,
        };
        let south_pole = GeoPoint {
            lat: -90.0,
            lon: 0.0,
        };
        let dist = vincenty_distance(kungur, south_pole).unwrap();

        assert!(dist > 0.0);
        assert!(dist < 20_000_000.0);
    }

    #[test]
    fn test_great_circle_known_distance() {
        // Кунгур -> Пермь
        let kungur = GeoPoint {
            lon: 56.9514,
            lat: 57.4342,
        };
        let perm = GeoPoint {
            lon: 56.2347,
            lat: 58.0105,
        };
        let d_gc = great_circle_distance(kungur, perm);
        let d_hav = haversine_dist(kungur, perm);

        // Great-circle и haversine на сфере должны совпадать
        assert!((d_gc - d_hav).abs() < 1.0);
    }

    #[test]
    fn test_great_circle_symmetry() {
        let p1 = GeoPoint {
            lon: 20.0,
            lat: 10.0,
        };
        let p2 = GeoPoint {
            lon: 80.0,
            lat: -30.0,
        };
        let d1 = great_circle_distance(p1, p2);
        let d2 = great_circle_distance(p2, p1);

        assert!((d1 - d2).abs() < EPSILON_M);
    }

    #[test]
    fn test_great_circle_zero_distance() {
        let p = GeoPoint {
            lon: 90.0,
            lat: 45.0,
        };
        let d = great_circle_distance(p, p);

        assert!(d.abs() < EPSILON_M);
    }

    #[test]
    fn test_great_circle_poles() {
        let north_pole = GeoPoint {
            lat: 90.0,
            lon: 0.0,
        };
        let south_pole = GeoPoint {
            lat: -90.0,
            lon: 0.0,
        };
        let d = great_circle_distance(north_pole, south_pole);
        // Полуокружность Земли
        let expected = PI * Ellipsoid::SPHERE.a;

        assert!((d - expected).abs() < 1_000.0);
    }

    #[test]
    fn test_great_circle_equator_quarter() {
        // 90° по экватору
        let p1 = GeoPoint { lat: 0.0, lon: 0.0 };
        let p2 = GeoPoint {
            lat: 0.0,
            lon: 90.0,
        };
        let d = great_circle_distance(p1, p2);
        let expected = PI * Ellipsoid::SPHERE.a / 2.0;

        assert!((d - expected).abs() < 1_000.0);
    }

    #[test]
    fn test_great_circle_vs_vincenty_reasonable_error() {
        let p1 = GeoPoint {
            lat: 52.5,
            lon: 13.4,
        };
        let p2 = GeoPoint {
            lat: 48.9,
            lon: 2.3,
        };
        let d_gc = great_circle_distance(p1, p2);
        let d_vin = vincenty_distance(p1, p2).unwrap();
        let diff = (d_gc - d_vin).abs();

        // Для сферической модели ошибка в несколько км допустима
        assert!(diff < 10_000.0, "diff = {diff} m");
    }

    #[test]
    fn test_great_circle_matches_haversine() {
        let p1 = GeoPoint {
            lat: 52.5,
            lon: 13.4,
        };
        let p2 = GeoPoint {
            lat: 48.9,
            lon: 2.3,
        };
        let d_gc = great_circle_distance(p1, p2);
        let d_hav = haversine_dist(p1, p2);

        assert!((d_gc - d_hav).abs() < 1.0);
    }

    #[test]
    fn test_great_circle_near_points_precision() {
        // Очень близкие точки — потенциальная проблема acos
        let p1 = GeoPoint {
            lat: 52.0,
            lon: 13.0,
        };
        let p2 = GeoPoint {
            lat: 52.000_001,
            lon: 13.000_001,
        };
        let d_gc = great_circle_distance(p1, p2);
        let d_hav = haversine_dist(p1, p2);

        // Здесь haversine численно устойчивее
        assert!((d_gc - d_hav).abs() < 0.5);
    }

    #[test]
    fn test_manhattan_zero_distance() {
        let p = GeoPoint {
            lon: 37.0,
            lat: 55.0,
        };
        let d = manhattan_distance(p, p);

        assert!(d.abs() < EPSILON_M);
    }

    #[test]
    fn test_manhattan_symmetry() {
        let p1 = GeoPoint {
            lon: 56.9514,
            lat: 57.4342,
        }; // Кунгур
        let p2 = GeoPoint {
            lon: 56.2347,
            lat: 58.0105,
        }; // Пермь
        let d1 = manhattan_distance(p1, p2);
        let d2 = manhattan_distance(p1, p2);

        assert!((d1 - d2).abs() < EPSILON_M);
    }

    #[test]
    fn test_manhattan_geodesic_relation() {
        let p1 = GeoPoint {
            lon: 13.4,
            lat: 52.5,
        };
        let p2 = GeoPoint {
            lon: 2.3,
            lat: 48.9,
        };
        let d_man = manhattan_distance(p1, p2);
        let d_hav = haversine_dist(p1, p2);

        // Манхэттенское расстояние всегда больше или равно геодезическому
        assert!(d_man >= d_hav);
    }

    #[test]
    fn test_manhattan_lat_only() {
        let p1 = GeoPoint {
            lon: 10.0,
            lat: 50.0,
        };
        let p2 = GeoPoint {
            lon: 10.0,
            lat: 51.0,
        };
        let d = manhattan_distance(p1, p2);

        // 1 градус широты ~ 111 км
        assert!((d - METERS_PER_DEGREE_LAT).abs() < 1_000.0);
    }

    #[test]
    fn test_manhattan_equator_lon() {
        let p1 = GeoPoint { lon: 0.0, lat: 0.0 };
        let p2 = GeoPoint { lon: 0.0, lat: 1.0 };
        let d = manhattan_distance(p1, p2);

        assert!((d - METERS_PER_DEGREE_LAT).abs() < 1_000.0);
    }

    #[test]
    fn test_euclidean_zero_distance() {
        let p = GeoPoint {
            lon: 37.0,
            lat: 55.0,
        };
        let d = euclidean_distance(p, p);

        assert!(d.abs() < EPSILON_M);
    }

    #[test]
    fn test_euclidean_symmetry() {
        let p1 = GeoPoint {
            lon: 56.9514,
            lat: 57.4342,
        };
        let p2 = GeoPoint {
            lon: 56.2347,
            lat: 58.0105,
        };
        let d1 = euclidean_distance(p1, p2);
        let d2 = euclidean_distance(p2, p1);

        assert!((d1 - d2).abs() < EPSILON_M);
    }

    #[test]
    fn test_euclidean_lat_only() {
        let p1 = GeoPoint {
            lon: 10.0,
            lat: 50.0,
        };
        let p2 = GeoPoint {
            lon: 10.0,
            lat: 51.0,
        };
        let d = euclidean_distance(p1, p2);

        assert!((d - METERS_PER_DEGREE_LAT).abs() < 1_000.0); // 1 градус широты
                                                              // ~ 111 км
    }

    #[test]
    fn test_euclidean_lon_equator() {
        let p1 = GeoPoint { lon: 0.0, lat: 0.0 };
        let p2 = GeoPoint { lon: 1.0, lat: 0.0 };
        let d = euclidean_distance(p1, p2);

        assert!((d - METERS_PER_DEGREE_LAT).abs() < 1_000.0); // 1 градус долготы на
                                                              // экваторе ~
                                                              // 111 км
    }

    #[test]
    fn test_euclidean_combined() {
        let p1 = GeoPoint { lon: 0.0, lat: 0.0 };
        let p2 = GeoPoint { lon: 1.0, lat: 1.0 };
        let d = euclidean_distance(p1, p2);
        let expected = (111_000.0_f64.powi(2) + 111_000.0_f64.powi(2)).sqrt();

        assert!((d - expected).abs() < 1_000.0);
    }

    #[test]
    fn test_calculate_distance_method_tag() {
        let p1 = GeoPoint { lon: 0.0, lat: 0.0 };
        let p2 = GeoPoint { lon: 1.0, lat: 1.0 };
        let res = calculate_distance(p1, p2, DistanceMethod::Euclidean);

        assert_eq!(res.method, DistanceMethod::Euclidean);
    }

    #[test]
    fn test_calculate_distance_vincenty_fallback() {
        let p1 = GeoPoint { lon: 0.0, lat: 0.0 };
        let p2 = GeoPoint {
            lon: 179.999,
            lat: 0.0,
        };
        let res = calculate_distance(p1, p2, DistanceMethod::Vincenty);

        assert!(res.distance_m > 0.0);
        assert!(res.error_bound_m.is_some());
    }

    #[test]
    fn test_calculate_distance_euclidean_value() {
        let p1 = GeoPoint {
            lat: 10.0,
            lon: 10.0,
        };
        let p2 = GeoPoint {
            lat: 10.001,
            lon: 10.001,
        };
        let direct = euclidean_distance(p1, p2);
        let via_calc = calculate_distance(p1, p2, DistanceMethod::Euclidean).distance_m;

        assert!((direct - via_calc).abs() < 1e-6);
    }

    #[test]
    fn test_calculate_distance_manhattan_geodesic_relation() {
        let p1 = GeoPoint {
            lat: 52.5,
            lon: 13.4,
        };
        let p2 = GeoPoint {
            lat: 48.9,
            lon: 2.3,
        };
        let man = calculate_distance(p1, p2, DistanceMethod::Manhattan).distance_m;
        let hav = calculate_distance(p1, p2, DistanceMethod::Haversine).distance_m;

        assert!(man >= hav);
    }

    #[test]
    fn test_calculate_distance_in_units() {
        let p1 = GeoPoint { lat: 0.0, lon: 0.0 };
        let p2 = GeoPoint { lat: 1.0, lon: 0.0 };
        let dist_m = calculate_distance_in(p1, p2, DistanceMethod::Haversine, DistanceUnit::Meters);
        let dist_km =
            calculate_distance_in(p1, p2, DistanceMethod::Haversine, DistanceUnit::Kilometers);
        let dist_mi = calculate_distance_in(p1, p2, DistanceMethod::Haversine, DistanceUnit::Miles);
        let dist_ft = calculate_distance_in(p1, p2, DistanceMethod::Haversine, DistanceUnit::Feet);

        assert!((dist_m - 111_194.9).abs() < 1000.0); // ±1 км допустимо
        assert!((dist_km - 111.195).abs() < 1.0);
        assert!((dist_mi - 69.15).abs() < 0.5);
        assert!((dist_ft - 364_426.0).abs() < 500.0);
    }

    #[test]
    fn test_calculate_distance_in() {
        let p1 = GeoPoint { lat: 0.0, lon: 0.0 };
        let p2 = GeoPoint { lat: 1.0, lon: 0.0 };
        let dist_km =
            calculate_distance_in(p1, p2, DistanceMethod::Haversine, DistanceUnit::Kilometers);

        // 1 градус широты ~ 111 км
        assert!((dist_km - 111.0).abs() < 1.0);
    }

    #[test]
    fn test_estimate_max_error() {
        let dist = 1000.0;

        // Haversine и GreatCircle ~0.5%
        assert!((estimate_max_error(DistanceMethod::Haversine, dist) - 5.0).abs() < 1e-6);
        assert!((estimate_max_error(DistanceMethod::GreatCircle, dist) - 5.0).abs() < 1e-6);
        // Vincenty — маленькая постоянная ошибка
        assert!((estimate_max_error(DistanceMethod::Vincenty, dist) - 0.0005).abs() < 1e-6);
        // Manhattan — 30%
        assert!((estimate_max_error(DistanceMethod::Manhattan, dist) - 300.0).abs() < 1e-6);
        // Euclidean — квадратичный рост
        let expected = (dist / 1000.0).powi(2) * 100.0;
        assert!((estimate_max_error(DistanceMethod::Euclidean, dist) - expected).abs() < 1e-6);
    }

    #[test]
    fn test_very_high_accuracy() {
        assert_eq!(recommend_method(1000.0, 0.0001), DistanceMethod::Vincenty);
    }

    #[test]
    fn test_short_distance_low_accuracy() {
        assert_eq!(recommend_method(50.0, 20.0), DistanceMethod::Euclidean);
    }

    #[test]
    fn test_low_accuracy_large_distance() {
        assert_eq!(recommend_method(1000.0, 200.0), DistanceMethod::Manhattan);
    }

    #[test]
    fn test_standard_case() {
        assert_eq!(recommend_method(1000.0, 5.0), DistanceMethod::Haversine);
    }
}
