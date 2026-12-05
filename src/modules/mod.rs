//! Module and plugin subsystem.
//!
//! Provides the architecture for external and internal extensions that add
//! commands, storage backends, or other functionality:
//!
//! - `api`: the [`Module`](api::Module) trait, the base plugin interface.
//! - `loader`: loading dynamic libraries (`.so`, `.dll`) and binding them.
//! - `plugin_manager`: loading, initializing, and dispatching commands.
//! - `wasm`: loading and running WASM plugins through `wasmtime`.
//!
//! Plugins may be built in (compiled with the project), dynamic (loaded from
//! `.so`/`.dll`), or WASM (loaded from `.wasm`).

pub mod api;
pub mod loader;
pub mod plugin_manager;
pub mod wasm;

pub use api::*;
pub use loader::*;
pub use plugin_manager::*;
pub use wasm::*;
