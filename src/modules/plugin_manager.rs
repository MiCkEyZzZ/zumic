//! Plugin manager.
//!
//! Loads native, dynamic, and WASM plugins and dispatches lifecycle and
//! command calls to them.

use std::path::PathBuf;

use wasmtime::Engine;

use crate::{
    command_registry::CommandRegistry, db_context::DbContext, DynamicModule, Module, WasmPlugin,
};

/// Plugin variant: built-in Rust, dynamic `.so`/`.dll`, or WASM.
pub enum Plugin {
    /// Built-in Rust module.
    Native(Box<dyn Module>),

    /// Dynamically loaded library module.
    Dynamic(DynamicModule),

    /// WebAssembly plugin.
    Wasm(WasmPlugin),
}

/// Loads plugins, initializes them, and dispatches commands.
pub struct Manager {
    /// Registered plugins.
    plugins: Vec<Plugin>,
}

impl Plugin {
    /// Initializes the plugin.
    ///
    /// # Errors
    ///
    /// - Returns an error message if initialization fails.
    pub fn init(
        &mut self,
        registry: &mut CommandRegistry,
        ctx: &mut DbContext,
    ) -> Result<(), String> {
        match self {
            Plugin::Native(m) => m.init(registry, ctx),
            Plugin::Dynamic(d) => d.module_mut().init(registry, ctx),
            Plugin::Wasm(w) => w.init(registry, ctx),
        }
    }

    /// Dispatches a command to the plugin.
    ///
    /// # Errors
    ///
    /// - Returns an error message if handling fails.
    pub fn handle(
        &mut self,
        command: &str,
        data: &[u8],
        ctx: &mut DbContext,
    ) -> Result<Vec<u8>, String> {
        match self {
            Plugin::Native(m) => m.handle(command, data, ctx),
            Plugin::Dynamic(d) => d.module_mut().handle(command, data, ctx),
            Plugin::Wasm(w) => w.handle(command, data, ctx),
        }
    }

    /// Runs the plugin's load hook.
    ///
    /// # Errors
    ///
    /// - Returns an error message if the hook fails.
    pub fn on_load(
        &mut self,
        registry: &mut CommandRegistry,
        ctx: &mut DbContext,
    ) -> Result<(), String> {
        match self {
            Plugin::Native(m) => m.on_load(registry, ctx),
            Plugin::Dynamic(d) => d.module_mut().on_load(registry, ctx),
            Plugin::Wasm(w) => w.on_load(registry, ctx),
        }
    }

    /// Runs the plugin's unload hook.
    ///
    /// # Errors
    ///
    /// - Returns an error message if the hook fails.
    pub fn on_unload(
        &mut self,
        ctx: &mut DbContext,
    ) -> Result<(), String> {
        match self {
            Plugin::Native(m) => m.on_unload(ctx),
            Plugin::Dynamic(d) => d.module_mut().on_unload(ctx),
            Plugin::Wasm(w) => w.on_unload(ctx),
        }
    }

    /// Runs the plugin's reload hook.
    ///
    /// # Errors
    ///
    /// - Returns an error message if the hook fails.
    pub fn on_reload(
        &mut self,
        ctx: &mut DbContext,
    ) -> Result<(), String> {
        match self {
            Plugin::Native(m) => m.on_reload(ctx),
            Plugin::Dynamic(d) => d.module_mut().on_reload(ctx),
            Plugin::Wasm(w) => w.on_reload(ctx),
        }
    }
}

impl Manager {
    /// Creates an empty manager.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            plugins: Vec::new(),
        }
    }

    /// Adds a built-in, statically compiled module.
    pub fn add_native(
        &mut self,
        module: Box<dyn Module>,
    ) {
        self.plugins.push(Plugin::Native(module));
    }

    /// Adds a dynamic plugin loaded from `.so`/`.dll`.
    ///
    /// # Safety
    ///
    /// The caller must ensure that:
    ///
    /// - The loaded library is trusted.
    /// - It exports a valid `create_module()` function and uses a compatible
    ///   ABI.
    /// - The module does not cause undefined behavior during initialization or
    ///   when `handle` is called.
    ///
    /// # Errors
    ///
    /// - Returns an error message if the library cannot be loaded.
    pub unsafe fn add_dynamic(
        &mut self,
        path: PathBuf,
    ) -> Result<(), String> {
        let dm = DynamicModule::load(path)?;
        self.plugins.push(Plugin::Dynamic(dm));
        Ok(())
    }

    /// Adds a WASM plugin.
    ///
    /// # Errors
    ///
    /// - Returns an error message if the module cannot be loaded.
    pub fn add_wasm(
        &mut self,
        path: &str,
        engine: &Engine,
    ) -> Result<(), String> {
        let wp = WasmPlugin::load(path, engine)?;
        self.plugins.push(Plugin::Wasm(wp));
        Ok(())
    }

    /// Initializes every plugin by running `on_load` followed by `init`.
    ///
    /// # Errors
    ///
    /// - Returns the first error reported by a plugin.
    pub fn init_all(
        &mut self,
        registry: &mut CommandRegistry,
        ctx: &mut DbContext,
    ) -> Result<(), String> {
        for plugin in &mut self.plugins {
            plugin.on_load(registry, ctx)?;
            plugin.init(registry, ctx)?;
        }
        Ok(())
    }

    /// Unloads every plugin by running `on_unload`.
    ///
    /// # Errors
    ///
    /// - Returns the first error reported by a plugin.
    pub fn unload_all(
        &mut self,
        ctx: &mut DbContext,
    ) -> Result<(), String> {
        for plugin in &mut self.plugins {
            plugin.on_unload(ctx)?;
        }
        Ok(())
    }

    /// Reloads every plugin by running `on_reload`.
    ///
    /// # Errors
    ///
    /// - Returns the first error reported by a plugin.
    pub fn reload_all(
        &mut self,
        ctx: &mut DbContext,
    ) -> Result<(), String> {
        for plugin in &mut self.plugins {
            plugin.on_reload(ctx)?;
        }
        Ok(())
    }
}

impl Default for Manager {
    /// Creates an empty manager.
    fn default() -> Self {
        Self::new()
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::{command_registry::CommandRegistry, db_context::DbContext, Module};

    // Test stub implementing `Module`.
    struct DummyModule {
        init_called: Arc<Mutex<bool>>,
        handle_called: Arc<Mutex<bool>>,
    }

    impl DummyModule {
        fn new() -> Self {
            Self {
                init_called: Arc::new(Mutex::new(false)),
                handle_called: Arc::new(Mutex::new(false)),
            }
        }
    }

    impl Module for DummyModule {
        fn name(&self) -> &'static str {
            "dummy"
        }
        fn init(
            &mut self,
            _registry: &mut CommandRegistry,
            _ctx: &mut DbContext,
        ) -> Result<(), String> {
            *self.init_called.lock().unwrap() = true;
            Ok(())
        }
        fn handle(
            &mut self,
            _command: &str,
            _data: &[u8],
            _ctx: &mut DbContext,
        ) -> Result<Vec<u8>, String> {
            *self.handle_called.lock().unwrap() = true;
            Ok(b"ok".to_vec())
        }
        fn on_load(
            &mut self,
            _registry: &mut CommandRegistry,
            _ctx: &mut DbContext,
        ) -> Result<(), String> {
            Ok(())
        }
        fn on_unload(
            &mut self,
            _ctx: &mut DbContext,
        ) -> Result<(), String> {
            Ok(())
        }
        fn on_reload(
            &mut self,
            _ctx: &mut DbContext,
        ) -> Result<(), String> {
            Ok(())
        }
    }

    #[test]
    fn test_manager_add_and_init_native() {
        let mut manager = Manager::new();
        let mut registry = CommandRegistry::new(); // Assumes a `new` method
                                                   // exists.
        let mut ctx = DbContext::new_inmemory();
        let dummy = Box::new(DummyModule::new());

        manager.add_native(dummy);

        assert!(manager.init_all(&mut registry, &mut ctx).is_ok());

        // `init` is covered indirectly; the flags are not inspected here.
    }

    #[test]
    fn test_manager_handle_native() {
        let mut manager = Manager::new();
        let mut registry = CommandRegistry::new();
        let mut ctx = DbContext::new_inmemory();
        let dummy = Box::new(DummyModule::new());

        manager.add_native(dummy);
        manager.init_all(&mut registry, &mut ctx).unwrap();

        // Access the first plugin; only one is registered.
        let res = manager.plugins[0].handle("test_cmd", b"data", &mut ctx);

        assert!(res.is_ok());
        assert_eq!(res.unwrap(), b"ok".to_vec());
    }

    #[test]
    fn test_manager_unload_and_reload() {
        let mut manager = Manager::new();
        let mut ctx = DbContext::new_inmemory();
        let dummy = Box::new(DummyModule::new());

        manager.add_native(dummy);

        assert!(manager.unload_all(&mut ctx).is_ok());
        assert!(manager.reload_all(&mut ctx).is_ok());
    }
}
