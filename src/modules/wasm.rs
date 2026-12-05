//! WebAssembly plugin support.
//!
//! [`WasmPlugin`] loads a `.wasm` module through `wasmtime` and exposes it as
//! a [`Module`].

use std::{
    collections::HashSet,
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};

use wasmtime::{Engine, Instance, Memory, Module as WasmModule, Store, TypedFunc};

use crate::{command_registry::CommandRegistry, db_context::DbContext, Module};

/// Plugin that runs a WebAssembly module and implements [`Module`].
///
/// Handles loading, initialization, function calls, and memory management
/// through `wasmtime`.
pub struct WasmPlugin {
    /// Instantiated WASM module.
    instance: Instance,

    /// Execution context for the module.
    store: Store<()>,

    /// WASM engine used for interrupts and store creation.
    engine: Engine,

    /// Pointers allocated through `malloc`, used to prevent double frees.
    allocated: HashSet<i32>,
}

impl WasmPlugin {
    /// Loads and instantiates a WASM module from `path`.
    ///
    /// # Errors
    ///
    /// - Returns an error if the module cannot be loaded or instantiated.
    pub fn load(
        path: &str,
        engine: &Engine,
    ) -> Result<Self, String> {
        let module =
            WasmModule::from_file(engine, path).map_err(|e| format!("WASM load error: {e}"))?;

        let mut store = Store::new(engine, ());

        store.set_epoch_deadline(1);
        store.epoch_deadline_trap();

        let instance = Instance::new(&mut store, &module, &[])
            .map_err(|e| format!("WASM instantiate error: {e}"))?;

        Ok(Self {
            instance,
            store,
            engine: engine.clone(),
            allocated: HashSet::new(),
        })
    }

    /// Returns the module's exported memory.
    fn memory(&mut self) -> Result<Memory, String> {
        self.instance
            .get_memory(&mut self.store, "memory")
            .ok_or_else(|| "WASM memory not found".into())
    }

    /// Calls the module's `malloc` and returns the allocated pointer.
    fn malloc(
        &mut self,
        size: i32,
    ) -> Result<i32, String> {
        let f: TypedFunc<i32, i32> = self
            .instance
            .get_typed_func(&mut self.store, "malloc")
            .map_err(|_| "WASM malloc not found".to_string())?;
        f.call(&mut self.store, size)
            .map_err(|e| format!("malloc failed: {e}"))
    }

    /// Calls the module's `free`, preventing double frees.
    fn free(
        &mut self,
        ptr: i32,
        len: i32,
    ) -> Result<(), String> {
        let f: TypedFunc<(i32, i32), ()> = self
            .instance
            .get_typed_func(&mut self.store, "free")
            .map_err(|_| "WASM free not found".to_string())?;
        if !self.allocated.remove(&ptr) {
            eprintln!("Warning: double free attempt at pointer {ptr}");
            return Ok(());
        }
        f.call(&mut self.store, (ptr, len))
            .map_err(|e| format!("free failed: {e}"))
    }

    /// Writes data to WASM memory and returns `(ptr, len)`.
    fn write_raw(
        &mut self,
        data: &[u8],
    ) -> Result<(i32, i32), String> {
        if data.len() > 1 << 20 {
            return Err("Input too large".into());
        }

        let len =
            i32::try_from(data.len()).map_err(|_| "Input length exceeds i32::MAX".to_string())?;

        let mem = self.memory()?;
        let ptr = self.malloc(len)?;
        let buf = mem.data_mut(&mut self.store);

        let start = usize::try_from(ptr).map_err(|_| "Invalid WASM memory pointer".to_string())?;
        let end = start
            .checked_add(data.len())
            .ok_or_else(|| "WASM memory overflow".to_string())?;

        if end > buf.len() {
            return Err("WASM memory overflow".into());
        }

        buf[start..end].copy_from_slice(data);

        self.allocated.insert(ptr);

        Ok((ptr, len))
    }

    /// Reads data from WASM memory at the specified pointer and length.
    fn read_raw(
        &mut self,
        ptr: i32,
        len: i32,
    ) -> Result<Vec<u8>, String> {
        let start = usize::try_from(ptr).map_err(|_| "Invalid WASM memory pointer".to_string())?;
        let len = usize::try_from(len).map_err(|_| "Invalid WASM memory length".to_string())?;

        let end = start
            .checked_add(len)
            .ok_or_else(|| "WASM memory overflow".to_string())?;

        let mem = self.memory()?;
        let buf = mem.data(&self.store);

        if end > buf.len() {
            return Err("WASM memory overflow".into());
        }

        Ok(buf[start..end].to_vec())
    }

    /// Calls a WASM function, interrupting it if it exceeds `timeout`.
    #[allow(clippy::needless_pass_by_value)]
    fn call_with_timeout(
        &mut self,
        func: TypedFunc<(i32, i32), i64>,
        args: (i32, i32),
        timeout: Duration,
    ) -> Result<i64, String> {
        let done = Arc::new(Mutex::new(false));
        let done_clone = Arc::clone(&done);
        let engine = self.engine.clone();

        let handle = thread::spawn(move || {
            thread::sleep(timeout);
            if !*done_clone.lock().unwrap() {
                engine.increment_epoch();
            }
        });

        let result = func
            .call(&mut self.store, args)
            .map_err(|e| format!("WASM handle call failed: {e}"))?;

        *done.lock().unwrap() = true;
        let _ = handle.join();
        Ok(result)
    }
}

impl Module for WasmPlugin {
    /// Returns the plugin name.
    fn name(&self) -> &'static str {
        "WASM"
    }

    /// Calls the exported `init` function when present.
    fn init(
        &mut self,
        _registry: &mut CommandRegistry,
        _ctx: &mut DbContext,
    ) -> Result<(), String> {
        if let Ok(f) = self
            .instance
            .get_typed_func::<(), ()>(&mut self.store, "init")
        {
            f.call(&mut self.store, ())
                .map_err(|e| format!("WASM init failed: {e}"))?;
        }
        Ok(())
    }

    /// Passes a command and payload to the WASM `handle` function.
    fn handle(
        &mut self,
        command: &str,
        data: &[u8],
        _ctx: &mut DbContext,
    ) -> Result<Vec<u8>, String> {
        let mut input = Vec::new();

        serde_cbor::to_writer(&mut input, &(command, data)).map_err(|e| e.to_string())?;

        let (in_ptr, in_len) = self.write_raw(&input)?;
        let f: TypedFunc<(i32, i32), i64> = self
            .instance
            .get_typed_func(&mut self.store, "handle")
            .map_err(|_| "WASM handle not found".to_string())?;
        let ret = self.call_with_timeout(f, (in_ptr, in_len), Duration::from_millis(100))?;
        let bytes = ret.to_le_bytes();
        let out_ptr = i32::from_le_bytes(bytes[..4].try_into().expect("4-byte slice"));
        let out_len = i32::from_le_bytes(bytes[4..].try_into().expect("4-byte slice"));
        let output = self.read_raw(out_ptr, out_len)?;

        self.free(in_ptr, in_len)?;
        self.free(out_ptr, out_len)?;

        Ok(output)
    }

    /// Calls the exported `on_load` function when present.
    fn on_load(
        &mut self,
        _reg: &mut CommandRegistry,
        _ctx: &mut DbContext,
    ) -> Result<(), String> {
        if let Ok(f) = self
            .instance
            .get_typed_func::<(), ()>(&mut self.store, "on_load")
        {
            let _ = f.call(&mut self.store, ());
        }
        Ok(())
    }

    /// Calls the exported `on_unload` function when present.
    fn on_unload(
        &mut self,
        _ctx: &mut DbContext,
    ) -> Result<(), String> {
        if let Ok(f) = self
            .instance
            .get_typed_func::<(), ()>(&mut self.store, "on_unload")
        {
            let _ = f.call(&mut self.store, ());
        }
        Ok(())
    }

    /// Calls the exported `on_reload` function when present.
    fn on_reload(
        &mut self,
        _ctx: &mut DbContext,
    ) -> Result<(), String> {
        if let Ok(f) = self
            .instance
            .get_typed_func::<(), ()>(&mut self.store, "on_reload")
        {
            let _ = f.call(&mut self.store, ());
        }
        Ok(())
    }
}
