//! Geospatial commands for storing, retrieving, and querying geographic
//! locations.
//!
//! This module provides commands for managing geospatial sets in the storage
//! engine. It supports adding locations, calculating distances between members,
//! retrieving member coordinates, and searching for members within a radius.
//!
//! The available commands include:
//!
//! - [`GeoAddCommand`] adds geographic locations to a geospatial set.
//! - [`GetDistCommand`] calculates the distance between two members.
//! - [`GeoPosCommand`] retrieves the coordinates of specified members.
//! - [`GeoRadiusCommand`] searches for members within a radius of coordinates.
//! - [`GeoRadiusByMemberCommand`] searches around an existing member.
//! - [`GoHashCommand`] represents the `GEOHASH` command, which is not
//!   implemented yet.
//! - [`GeoSearchCommand`] represents the `GEOSEARCH` command, which is not
//!   implemented yet.
//!
//! [`GeoSearchFrom`] defines the possible origins for a geospatial search:
//! an existing member or explicit longitude and latitude coordinates.
//!
//! Distance and radius units default to meters (`m`) when omitted.
//! All implemented commands use [`CommandExecute`] and return results
//! represented by [`Value`] instances.

use super::CommandExecute;
use crate::{GeoPoint, Sds, StorageEngine, StoreError, Value};

/// Adds one or more geographic locations to a geospatial set.
#[derive(Debug)]
pub struct GeoAddCommand {
    /// Key identifying the geospatial set in the storage engine
    pub key: String,

    /// Geographic locations represented as `(longitude, latitude, member)`
    /// tuples
    pub points: Vec<(f64, f64, String)>,
}

impl CommandExecute for GeoAddCommand {
    fn execute(
        &self,
        store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        let key = Sds::from_str(&self.key);
        let mut added = 0;
        for (lon, lat, member) in &self.points {
            let member_sds = Sds::from_str(member);
            if store.geo_add(&key, *lon, *lat, &member_sds)? {
                added += 1;
            }
        }
        Ok(Value::Int(added))
    }

    fn command_name(&self) -> &'static str {
        "GEOADD"
    }
}

/// Calculates the distance between two members of a geospatial set.
#[derive(Debug)]
pub struct GetDistCommand {
    /// Key identifying the geospatial set.
    pub key: String,

    /// Name of the first member.
    pub member1: String,

    /// Name of the second member.
    pub member2: String,

    /// Optional distance unit. Defaults to meters (`m`) when omitted.
    pub unit: Option<String>,
}

impl CommandExecute for GetDistCommand {
    fn execute(
        &self,
        store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        let key = Sds::from_str(&self.key);
        let unit = self.unit.as_deref().unwrap_or("m");

        let member1 = Sds::from_str(&self.member1);
        let member2 = Sds::from_str(&self.member2);

        match store.geo_dist(&key, &member1, &member2, unit)? {
            Some(distance) => Ok(Value::Float(distance)),
            None => Ok(Value::Null),
        }
    }

    fn command_name(&self) -> &'static str {
        "GEODIST"
    }
}

/// Retrieves the geographic coordinates of one or more members.
#[derive(Debug)]
pub struct GeoPosCommand {
    /// Key identifying the geospatial set.
    pub key: String,

    /// Names of the members whose coordinates should be retrieved.
    pub members: Vec<String>,
}

impl CommandExecute for GeoPosCommand {
    fn execute(
        &self,
        store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        let key = Sds::from_str(&self.key);
        let mut result = Vec::with_capacity(self.members.len());
        for mem in &self.members {
            let mem_sds = Sds::from_str(mem);
            match store.geo_pos(&key, &mem_sds)? {
                Some(GeoPoint { lon, lat }) => {
                    result.push(Value::Array(vec![Value::Float(lon), Value::Float(lat)]));
                }
                None => {
                    result.push(Value::Null);
                }
            }
        }
        Ok(Value::Array(result))
    }

    fn command_name(&self) -> &'static str {
        "GEOPOS"
    }
}

/// Searches for geospatial members within a radius of a specified coordinate.
#[derive(Debug)]
pub struct GeoRadiusCommand {
    /// Key identifying the geospatial set.
    pub key: String,

    /// Longitude of the search center.
    pub lon: f64,

    /// Latitude of the search center.
    pub lat: f64,

    /// Search radius.
    pub radius: f64,

    /// Optional radius unit. Defaults to meters (`m`) when omitted.
    pub unit: Option<String>,
}

impl CommandExecute for GeoRadiusCommand {
    fn execute(
        &self,
        store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        let key = Sds::from_str(&self.key);
        let unit = self.unit.as_deref().unwrap_or("m");

        let members = store.geo_radius(&key, self.lon, self.lat, self.radius, unit)?;

        // members: Vec<(String, f64, GeoPoint)>
        let result = members
            .into_iter()
            .map(|(member, dist, GeoPoint { lon, lat })| {
                Value::Array(vec![
                    Value::Str(Sds::from_str(&member)),
                    Value::Float(dist),
                    Value::Float(lon),
                    Value::Float(lat),
                ])
            })
            .collect();

        Ok(Value::Array(result))
    }

    fn command_name(&self) -> &'static str {
        "GEORADIUS"
    }
}

/// Searches for geospatial members within a radius of an existing member.
#[derive(Debug)]
pub struct GeoRadiusByMemberCommand {
    /// Key identifying the geospatial set.
    pub key: String,

    /// Name of the member used as the search center.
    pub member: String,

    /// Search radius.
    pub radius: f64,

    /// Optional radius unit. Defaults to meters (`m`) when omitted.
    pub unit: Option<String>,
}

impl CommandExecute for GeoRadiusByMemberCommand {
    fn execute(
        &self,
        store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        let key = Sds::from_str(&self.key);
        let unit = self.unit.as_deref().unwrap_or("m");
        let member = Sds::from_str(&self.member);

        let Some(pos) = store.geo_pos(&key, &member)? else {
            return Ok(Value::Array(vec![])); // member не найден
        };

        let members = store.geo_radius(&key, pos.lon, pos.lat, self.radius, unit)?;

        let result = members
            .into_iter()
            .map(|(member, dist, GeoPoint { lon, lat })| {
                Value::Array(vec![
                    Value::Str(Sds::from_str(&member)),
                    Value::Float(dist),
                    Value::Float(lon),
                    Value::Float(lat),
                ])
            })
            .collect();

        Ok(Value::Array(result))
    }

    fn command_name(&self) -> &'static str {
        "GEORADIUSBYMEMBER"
    }
}

/// Represents a command for retrieving geohashes for specified members.
#[derive(Debug)]
pub struct GoHashCommand {
    /// Key identifying the geospatial set.
    pub key: String,

    /// Names of the members whose geohashes should be retrieved.
    pub members: Vec<String>,
}

impl CommandExecute for GoHashCommand {
    fn execute(
        &self,
        _store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        unimplemented!("GEOHASH is not implemented yet")
    }

    fn command_name(&self) -> &'static str {
        "GEOHASH"
    }
}

/// Defines the origin of a geospatial search.
#[derive(Debug)]
pub enum GeoSearchFrom {
    /// Uses the geographic coordinates of an existing member as the search
    /// origin.
    Member(String),

    /// Uses an explicit longitude and latitude as the search origin.
    LoLat {
        /// Longitude of the search origin.
        lon: f64,

        /// Latitude of the search origin.
        lat: f64,
    },
}

/// Represents a command for searching a geospatial set using a specified origin
/// and radius.
#[derive(Debug)]
pub struct GeoSearchCommand {
    /// Key identifying the geospatial set.
    pub key: String,

    /// Origin from which the search radius is measured.
    pub from: GeoSearchFrom,

    /// Search radius.
    pub radius: f64,

    /// Optional distance unit, such as meters or kilometers.
    pub unit: Option<String>,

    /// Whether to include the distance from the search origin in each result.
    pub with_dist: bool,

    /// Whether to include geographic coordinates in each result.
    pub with_coord: bool,

    /// Optional maximum number of results to return.
    pub count: Option<usize>,
}

impl CommandExecute for GeoSearchCommand {
    fn execute(
        &self,
        _store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        unimplemented!("GEOSEARCH is not implemented yet")
    }

    fn command_name(&self) -> &'static str {
        "GEOSEARCH"
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use super::*;
    use crate::InMemoryStore;

    /// Вспомогалка: создаём память и заполняем точками.
    fn setup_store() -> StorageEngine {
        let engine = StorageEngine::Memory(InMemoryStore::new());
        let key = "places";

        engine
            .geo_add(&Sds::from_str(key), 0.0, 0.0, &Sds::from_str("origin"))
            .unwrap();
        engine
            .geo_add(&Sds::from_str(key), 0.001, 0.0, &Sds::from_str("east"))
            .unwrap();
        engine
            .geo_add(&Sds::from_str(key), 0.0, 0.001, &Sds::from_str("north"))
            .unwrap();
        engine
    }

    #[test]
    fn test_geoadd_command() {
        let mut engine = StorageEngine::Memory(InMemoryStore::new());
        let cmd = GeoAddCommand {
            key: "cities".into(),
            points: vec![
                (2.3522, 48.8566, "paris".into()),
                (13.4050, 52.5200, "berlin".into()),
            ],
        };
        let res = cmd.execute(&mut engine).unwrap();

        assert_eq!(res, Value::Int(2));

        // повторная вставка ни к чему не добавит
        let res2 = cmd.execute(&mut engine).unwrap();

        assert_eq!(res2, Value::Int(0));
    }

    #[test]
    fn test_geodist_command() {
        let mut engine = setup_store();
        let cmd = GetDistCommand {
            key: "places".into(),
            member1: "origin".into(),
            member2: "east".into(),
            unit: Some("m".into()),
        };
        let res = cmd.execute(&mut engine).unwrap();

        if let Value::Float(d) = res {
            // около 111 метров
            assert!((d - 111.0).abs() < 10.0);
        } else {
            panic!("Expected Float");
        }

        // непонятный член -> Null
        let cmd2 = GetDistCommand {
            key: "places".into(),
            member1: "origin".into(),
            member2: "missing".into(),
            unit: None,
        };

        assert_eq!(cmd2.execute(&mut engine).unwrap(), Value::Null);
    }

    #[test]
    fn test_geopos_command() {
        let mut engine = setup_store();
        let cmd = GeoPosCommand {
            key: "places".into(),
            members: vec!["origin".into(), "missing".into()],
        };
        let res = cmd.execute(&mut engine).unwrap();
        if let Value::Array(arr) = res {
            // первый элемент — [0.0,0.0], второй — Null
            assert_eq!(
                arr[0],
                Value::Array(vec![Value::Float(0.0), Value::Float(0.0)])
            );
            assert_eq!(arr[1], Value::Null);
        } else {
            panic!("Expected Array");
        }
    }

    #[test]
    fn test_georadius_command() {
        let mut engine = setup_store();
        let cmd = GeoRadiusCommand {
            key: "places".into(),
            lon: 0.0,
            lat: 0.0,
            radius: 200.0, // метров
            unit: Some("m".into()),
        };
        let res = cmd.execute(&mut engine).unwrap();
        if let Value::Array(arr) = res {
            // origin (0m) и east (~111m) и north (~111m) войдут
            let members: Vec<String> = arr
                .into_iter()
                .map(|item| {
                    if let Value::Array(inner) = item {
                        if let Value::Str(s) = &inner[0] {
                            s.to_string()
                        } else {
                            panic!()
                        }
                    } else {
                        panic!()
                    }
                })
                .collect();
            assert!(members.contains(&"origin".to_string()));
            assert!(members.contains(&"east".to_string()));
            assert!(members.contains(&"north".to_string()));
        } else {
            panic!("Expected Array");
        }
    }

    #[test]
    fn test_georadiusbymember_command() {
        let mut engine = setup_store();
        let cmd = GeoRadiusByMemberCommand {
            key: "places".into(),
            member: "origin".into(),
            radius: 200.0,
            unit: None, // по умолчанию метры
        };
        let res = cmd.execute(&mut engine).unwrap();
        if let Value::Array(arr) = res {
            let members: Vec<String> = arr
                .into_iter()
                .map(|item| {
                    if let Value::Array(inner) = item {
                        if let Value::Str(s) = &inner[0] {
                            s.to_string()
                        } else {
                            panic!()
                        }
                    } else {
                        panic!()
                    }
                })
                .collect();
            assert!(members.contains(&"origin".to_string()));
            assert!(members.contains(&"east".to_string()));
            assert!(members.contains(&"north".to_string()));
        } else {
            panic!("Expected Array");
        }
    }
}
