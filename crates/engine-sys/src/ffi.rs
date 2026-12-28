use crate::memory::{Budget, largest};
use local_llm_core::cpu::LoadError;
use std::{
    ffi::{CStr, CString, c_char, c_void},
    fs::File,
    os::fd::AsRawFd,
    ptr::null_mut,
    sync::{
        Once,
        atomic::{AtomicBool, Ordering},
    },
};

#[allow(
    non_camel_case_types,
    non_upper_case_globals,
    non_snake_case,
    dead_code,
    clippy::all
)]
mod sys {
    include!("../../../native/bindings.rs");
}
use sys::*;

type Result<T> = std::result::Result<T, &'static str>;

extern "C" fn silent(_: ggml_log_level, _: *const c_char, _: *mut c_void) {}
extern "C" fn abort(data: *mut c_void) -> bool {
    // SAFETY: Engine borrows this flag until after context destruction. The only
    // concurrent access is atomic. No allocation, unwind or thread-local state.
    unsafe { &*data.cast::<AtomicBool>() }.load(Ordering::Relaxed)
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
#[repr(transparent)]
pub struct Token(i32);

/// One worker thread owns the model, context and batch. Raw handles
/// never leave this module. All are nullable during partial initialization.
pub struct Engine<'a> {
    model: *mut llama_model,
    ctx: *mut llama_context,
    batch: *mut llama_batch_ext,
    vocab_size: usize,
    vocab: *const llama_vocab,
    stop: &'a AtomicBool,
    position: i32,
    limit: i32,
    ready: bool,
    batch_size: usize,
    usage: local_usage,
}

fn intel_gpu() -> Result<ggml_backend_dev_t> {
    // SAFETY: Called after backend initialization. Registry entries, devices and
    // their NUL-terminated descriptions live until process exit.
    unsafe {
        let reg = ggml_backend_reg_by_name(c"Vulkan".as_ptr());
        if !reg.is_null() {
            for i in 0..ggml_backend_reg_dev_count(reg).min(16) {
                let dev = ggml_backend_reg_dev_get(reg, i);
                if dev.is_null() || ggml_backend_dev_type(dev) != GGML_BACKEND_DEVICE_TYPE_IGPU {
                    continue;
                }
                let description = ggml_backend_dev_description(dev);
                if !description.is_null()
                    && CStr::from_ptr(description).to_bytes().starts_with(b"Intel")
                {
                    return Ok(dev);
                }
            }
        }
    }
    Err("Intel integrated Vulkan device unavailable")
}

// ggml aborts for an unavailable requested backend. Ask the matching
// OpenVINO 2026.5.1 C runtime first, before registering ggml-openvino.
#[cfg(feature = "intel-npu")]
fn npu_visible() -> bool {
    // Layout and ownership from openvino/c/ov_core.h.
    #[repr(C)]
    struct Devices {
        names: *mut *mut c_char,
        count: usize,
    }
    unsafe extern "C" {
        fn ov_core_create(core: *mut *mut c_void) -> i32;
        fn ov_core_free(core: *mut c_void);
        fn ov_core_get_available_devices(core: *const c_void, devices: *mut Devices) -> i32;
        fn ov_available_devices_free(devices: *mut Devices);
    }
    let mut core = null_mut();
    let mut list = Devices {
        names: null_mut(),
        count: 0,
    };
    // SAFETY: All out pointers are aligned local values. Only a successful
    // query transfers ownership of the array of count NUL-terminated names.
    // Each is borrowed while the array is live. Free the list and opaque
    // core exactly once with the allocating library, on this same thread.
    unsafe {
        if ov_core_create(&mut core) != 0 || core.is_null() {
            return false;
        }
        let mut present = false;
        if ov_core_get_available_devices(core, &mut list) == 0 {
            if !list.names.is_null() && list.count <= 16 {
                for i in 0..list.count {
                    let name = *list.names.add(i);
                    if !name.is_null()
                        && matches!(CStr::from_ptr(name).to_bytes(), b"NPU" | b"NPU.0")
                    {
                        present = true;
                        break;
                    }
                }
            }
            ov_available_devices_free(&mut list);
        }
        ov_core_free(core);
        present
    }
}

#[cfg(feature = "intel-npu")]
fn intel_npu() -> Result<ggml_backend_dev_t> {
    // SAFETY: The two fixed libraries are from the same pinned read-only
    // bundle as libllama. The registry retains the libraries, devices and
    // NUL-terminated descriptions until process exit. No plugin search.
    unsafe {
        static LOADED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if !*LOADED.get_or_init(|| {
            npu_visible()
                && !ggml_backend_load(c"/engine/libggml-cpu-haswell.so".as_ptr()).is_null()
                && !ggml_backend_load(c"/engine/libggml-openvino.so".as_ptr()).is_null()
        }) {
            return Err("OpenVINO unavailable");
        }
        let reg = ggml_backend_reg_by_name(c"OPENVINO".as_ptr());
        if !reg.is_null() {
            for i in 0..ggml_backend_reg_dev_count(reg).min(16) {
                let dev = ggml_backend_reg_dev_get(reg, i);
                if dev.is_null() {
                    continue;
                }
                let description = ggml_backend_dev_description(dev);
                if !description.is_null() {
                    let label = CStr::from_ptr(description).to_bytes();
                    if label.starts_with(b"GGML_OPENVINO_DEVICE=NPU (selected) - ")
                        || label.starts_with(b"GGML_OPENVINO_DEVICE=NPU.0 (selected) - ")
                    {
                        return Ok(dev);
                    }
                }
            }
        }
    }
    Err("Intel NPU unavailable")
}

impl<'a> Engine<'a> {
    /// A zero layer limit selects the independent CPU registry. Report the
    /// chosen limit before real allocations, even if a driver then aborts.
    pub fn load(
        file: &File,
        context: u32,
        stop: &'a AtomicBool,
        limit: u32,
        planned: impl FnOnce(u32) -> Result<()>,
    ) -> std::result::Result<Self, LoadError> {
        Self::open(file, context, stop, limit, false, planned)
    }

    /// Run discovery in a disposable process. Upstream ggml aborts when
    /// the requested device is missing, including on a driver mismatch.
    #[cfg(feature = "intel-npu")]
    pub fn check_npu() -> Result<()> {
        intel_npu().map(|_| ())
    }

    #[cfg(feature = "intel-npu")]
    pub fn load_npu(
        file: &File,
        context: u32,
        stop: &'a AtomicBool,
    ) -> std::result::Result<Self, LoadError> {
        Self::open(file, context, stop, 257, true, |_| Ok(()))
    }

    fn open(
        file: &File,
        context: u32,
        stop: &'a AtomicBool,
        limit: u32,
        npu: bool,
        planned: impl FnOnce(u32) -> Result<()>,
    ) -> std::result::Result<Self, LoadError> {
        if !(512..=8192).contains(&context) || limit > 257 {
            return Err(LoadError::Context);
        }
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get().min(8)) as i32;
        let path = CString::new(format!("/proc/self/fd/{}", file.as_raw_fd()))
            .map_err(|_| LoadError::Mount)?;
        static INIT: Once = Once::new();
        INIT.call_once(|| {
            // SAFETY: Initialize once. The callback ignores all arguments and
            // lives for the process. No native handles cross a worker boundary.
            unsafe {
                llama_log_set(Some(silent), null_mut());
                llama_backend_init();
            }
        });
        // NPU execution uses one sequence, two host threads at most and
        // the OpenVINO static prefill width. Never retry a partial placement.
        let threads = if npu { threads.min(2) } else { threads };
        let gpu = if npu {
            #[cfg(feature = "intel-npu")]
            {
                intel_npu().map_err(|_| LoadError::Device)?
            }
            #[cfg(not(feature = "intel-npu"))]
            {
                return Err(LoadError::Device);
            }
        } else if limit == 0 {
            null_mut()
        } else {
            intel_gpu().map_err(|_| LoadError::Device)?
        };
        let mut devices = [gpu, null_mut()];
        let batch_size = if (1..257).contains(&limit) { 128 } else { 256 };
        let budget = || {
            let device = if gpu.is_null() {
                None
            } else {
                let (mut free, mut total) = (0, 0);
                // SAFETY: Live registry device and distinct writable counters.
                unsafe { ggml_backend_dev_memory(gpu, &mut free, &mut total) };
                Some((free as u64, total as u64))
            };
            Budget::read(device).ok_or(LoadError::Counters)
        };
        let initial = budget()?;
        // SAFETY: Both constructors return initialized, caller-owned parameters.
        let (mut params, mut config) =
            unsafe { (llama_model_default_params(), llama_context_default_params()) };
        params.devices = devices.as_mut_ptr();
        config.n_ctx = context;
        config.n_batch = batch_size;
        config.n_ubatch = batch_size;
        // The single chat sequence only needs the last position's output.
        // Use the same bound for memory estimates and the live graph.
        config.n_outputs_max = 1;
        config.n_threads = threads;
        config.n_threads_batch = threads;
        config.type_k = GGML_TYPE_F16;
        config.type_v = GGML_TYPE_F16;
        config.flash_attn_type = LLAMA_FLASH_ATTN_TYPE_AUTO;
        config.offload_kqv = !gpu.is_null();
        config.op_offload = !gpu.is_null();
        config.abort_callback = Some(abort);
        config.abort_callback_data = std::ptr::from_ref(stop).cast_mut().cast();

        let open = |layers: i32, estimate: bool| -> std::result::Result<Self, LoadError> {
            if stop.load(Ordering::Relaxed) {
                return Err(LoadError::Worker);
            }
            let mut params = params;
            params.n_gpu_layers = layers;
            params.no_alloc = estimate;
            params.load_mode = if estimate {
                LLAMA_LOAD_MODE_NONE
            } else {
                LLAMA_LOAD_MODE_MMAP
            };
            let mut engine = Self {
                model: null_mut(),
                ctx: null_mut(),
                batch: null_mut(),
                vocab_size: 0,
                vocab: std::ptr::null(),
                stop,
                position: 0,
                limit: context as i32,
                ready: false,
                batch_size: batch_size as usize,
                usage: local_usage {
                    shared: 0,
                    device: 0,
                    layers: 0,
                    gpu_layers: 0,
                },
            };
            // SAFETY: The verified fd, path and null-terminated device list live
            // through the synchronous open. The model owns any resulting mapping.
            // Context and stop flag outlive all callbacks. Drop releases partial
            // objects. local_measure only borrows them and copies counters.
            unsafe {
                engine.model = llama_model_load_from_file(path.as_ptr(), params);
                if engine.model.is_null() {
                    return Err(LoadError::Model);
                }
                engine.ctx = llama_init_from_model(engine.model, config);
                if engine.ctx.is_null()
                    || llama_n_ctx(engine.ctx) != context
                    || !local_measure(engine.model, engine.ctx, gpu, &mut engine.usage)
                {
                    return Err(LoadError::Context);
                }
            }
            Ok(engine)
        };
        let full = open(if gpu.is_null() { 0 } else { -1 }, true)?;
        // SAFETY: The metadata model is still owned by full.
        let skip = unsafe { llama_model_n_layer_nextn(full.model) };
        if !(0..=256).contains(&skip) {
            return Err(LoadError::Model);
        }
        let estimate = full.usage;
        drop(full);
        let native_count = |n: u32| if n > 1 { n as i32 + skip } else { n as i32 };
        let mut selected = estimate;
        if npu && estimate.gpu_layers != estimate.layers {
            return Err(LoadError::Device);
        }
        if estimate.gpu_layers > limit || !initial.fits(estimate.shared, estimate.device) {
            if npu {
                return Err(LoadError::Memory {
                    required: estimate.shared,
                    budget: initial.shared,
                });
            }
            let high = limit.min(estimate.gpu_layers.saturating_sub(1));
            largest(high, |n| {
                let Ok(probe) = open(native_count(n), true) else {
                    return false;
                };
                let usage = probe.usage;
                if usage.gpu_layers != n || !initial.fits(usage.shared, usage.device) {
                    return false;
                }
                selected = usage;
                true
            })
            .ok_or(LoadError::Memory {
                required: estimate.shared,
                budget: initial.shared,
            })?;
        }
        let count = selected.gpu_layers;
        planned(count).map_err(|_| LoadError::Worker)?;
        let current = budget()?;
        if !current.fits(selected.shared, selected.device) {
            return Err(LoadError::Memory {
                required: selected.shared,
                budget: current.shared,
            });
        }
        let mut engine = open(native_count(count), false)?;
        let usage = engine.usage;
        if usage.gpu_layers != count {
            return Err(LoadError::Device);
        }
        if !current.fits(usage.shared, usage.device) {
            return Err(LoadError::Memory {
                required: usage.shared,
                budget: current.shared,
            });
        }
        // SAFETY: Both model and context are initialized and uniquely owned.
        // Dependent handles are checked and freed before their owners.
        unsafe {
            engine.vocab = llama_model_get_vocab(engine.model);
            if engine.vocab.is_null() || llama_get_memory(engine.ctx).is_null() {
                return Err(LoadError::Context);
            }
            let size = llama_vocab_n_tokens(engine.vocab);
            if !(1..=1_048_576).contains(&size) {
                return Err(LoadError::Model);
            }
            engine.vocab_size = size as usize;
            engine.batch = llama_batch_ext_init(engine.ctx);
            if engine.batch.is_null() {
                return Err(LoadError::Allocation);
            }
        }
        if !gpu.is_null() {
            // Compile and run a minimal graph before accepting a real prompt.
            engine.decode(&[Token(0)]).map_err(|_| LoadError::Device)?;
            engine.reset();
        }
        Ok(engine)
    }

    pub fn placement(&self) -> (u32, u32) {
        (self.usage.gpu_layers, self.usage.layers)
    }

    pub fn position(&self) -> usize {
        self.position as usize
    }

    pub fn reset(&mut self) {
        // SAFETY: Exclusive owner of initialized objects. Drain native work
        // before clearing all positions, including recurrent state.
        unsafe {
            llama_synchronize(self.ctx);
            llama_memory_clear(llama_get_memory(self.ctx), true);
        }
        self.position = 0;
        self.ready = false;
    }

    pub fn tokenize(&self, text: &str, special: bool, output: &mut [Token]) -> Option<usize> {
        // SAFETY: Token is transparent over llama_token (i32). Both byte and
        // output lengths are exact, checked i32s. Neither slice is retained.
        let n = unsafe {
            llama_tokenize(
                self.vocab,
                text.as_ptr().cast(),
                text.len().try_into().ok()?,
                output.as_mut_ptr().cast(),
                output.len().try_into().ok()?,
                false,
                special,
            )
        };
        usize::try_from(n).ok().filter(|&n| n <= output.len())
    }

    pub fn decode(&mut self, tokens: &[Token]) -> Result<()> {
        self.ready = false;
        let chunks = tokens.chunks(self.batch_size);
        let count = chunks.len();
        for (batch, chunk) in chunks.enumerate() {
            if self.stop.load(Ordering::Relaxed) {
                return Err("stopped");
            }
            // SAFETY: One sequence, at most n_batch entries, checked positions
            // and indices. set_pos copies up to four coordinates for M-RoPE.
            // The batch and context remain uniquely owned across process().
            unsafe {
                llama_batch_ext_clear(self.batch);
                for token in chunk {
                    if self.position >= self.limit {
                        return Err("context full");
                    }
                    let index = llama_batch_ext_add_token(self.batch, 0, token.0);
                    let pos = [self.position; 4];
                    if index < 0 || !llama_batch_ext_set_pos(self.batch, index, pos.as_ptr()) {
                        return Err("batch");
                    }
                    self.position += 1;
                }
                // Only the final chunk needs a prediction. Earlier chunks
                // advance model state without transferring a vocabulary row.
                if batch + 1 == count
                    && !llama_batch_ext_set_output_logits(self.batch, chunk.len() as i32 - 1, true)
                {
                    return Err("logits");
                }
                if llama_process(self.ctx, LLAMA_PROCESS_TYPE_DECODE, self.batch) != 0 {
                    return Err("decode");
                }
            }
        }
        self.ready = !tokens.is_empty();
        Ok(())
    }

    pub fn sample(&mut self, output: &mut [u8]) -> Result<Option<(Token, usize)>> {
        if !std::mem::take(&mut self.ready) {
            return Err("no logits");
        }
        let capacity = output.len().try_into().map_err(|_| "piece buffer")?;
        // SAFETY: The final position requested one full row. The accessor
        // synchronizes the live context and returns n_vocab contiguous floats.
        // The length comes from the same pinned model and is bounded at load.
        // The view ends before the next engine operation. No handles escape.
        let id = unsafe {
            let row = llama_get_logits_ith(self.ctx, -1);
            if row.is_null() {
                return Err("logits");
            }
            super::greedy(std::slice::from_raw_parts(row, self.vocab_size)).ok_or("sample")?
        };
        // SAFETY: The selected index is in range for this live vocabulary.
        // The piece buffer is writable for capacity bytes and is not retained.
        unsafe {
            if llama_vocab_is_eog(self.vocab, id) {
                return Ok(None);
            }
            let len = llama_token_to_piece(
                self.vocab,
                id,
                output.as_mut_ptr().cast(),
                capacity,
                0,
                true,
            );
            let size = usize::try_from(len).map_err(|_| "piece too large")?;
            Ok(Some((Token(id), size)))
        }
    }
}

impl Drop for Engine<'_> {
    fn drop(&mut self) {
        // SAFETY: Each non-null pointer came from its matching constructor.
        // Free once, on the owner thread, before the model and stop flag die.
        unsafe {
            if !self.batch.is_null() {
                llama_batch_ext_free(self.batch);
            }
            if !self.ctx.is_null() {
                llama_free(self.ctx);
            }
            if !self.model.is_null() {
                llama_model_free(self.model);
            }
        }
    }
}
