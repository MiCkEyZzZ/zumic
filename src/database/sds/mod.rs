//! Simple dynamic string (SDS) implementation.
//!
//! Provides the compact `Sds` storage type, its core operations, and numeric
//! conversion helpers.

pub mod sds_base;
pub mod sds_numeric;
pub mod sds_search;
pub mod sds_transform;

pub use sds_base::*;
pub use sds_numeric::*;
