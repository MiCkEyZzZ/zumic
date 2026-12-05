//! Plugin module interface.
//!
//! Defines the [`Module`] trait implemented by every plugin.

use crate::{command_registry::CommandRegistry, db_context::DbContext};

/// Common interface implemented by all modules.
pub trait Module {
    /// Returns the unique module name.
    fn name(&self) -> &str;

    /// Initializes the module; called once when the module is loaded.
    ///
    /// # Errors
    ///
    /// - Returns an error message if initialization fails.
    fn init(
        &mut self,
        registry: &mut CommandRegistry,
        ctx: &mut DbContext,
    ) -> Result<(), String>;

    /// Handles an incoming command and returns the response bytes.
    ///
    /// # Errors
    ///
    /// - Returns an error message if handling fails.
    fn handle(
        &mut self,
        command: &str,
        data: &[u8],
        ctx: &mut DbContext,
    ) -> Result<Vec<u8>, String>;

    /// Lifecycle hook invoked when the module is loaded.
    ///
    /// # Errors
    ///
    /// - Returns an error message if the hook fails.
    fn on_load(
        &mut self,
        _registry: &mut CommandRegistry,
        _ctx: &mut DbContext,
    ) -> Result<(), String> {
        Ok(())
    }

    /// Lifecycle hook invoked when the module is unloaded.
    ///
    /// # Errors
    ///
    /// - Returns an error message if the hook fails.
    fn on_unload(
        &mut self,
        _ctx: &mut DbContext,
    ) -> Result<(), String> {
        Ok(())
    }

    /// Lifecycle hook invoked when the module is reloaded.
    ///
    /// # Errors
    ///
    /// - Returns an error message if the hook fails.
    fn on_reload(
        &mut self,
        _ctx: &mut DbContext,
    ) -> Result<(), String> {
        Ok(())
    }
}
