//! Bitmap data structures.
//!
//! Re-exports the core [`Bitmap`] bit array, its shared lookup tables, and the
//! SIMD-accelerated population-count helpers.

pub mod bitmap_base;
pub mod bitmap_common;
pub mod bitmap_compressed;
pub mod bitmap_field;
pub mod bitmap_search;
pub mod bitmap_simd;
pub mod error;

pub use bitmap_base::*;
pub use bitmap_common::*;
