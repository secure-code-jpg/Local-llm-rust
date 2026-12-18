use std::{
    ffi::{CString, c_char, c_void},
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

#[derive(Default, Clone, Copy)]
#[repr(transparent)]
pub struct Token(i32);

/// One worker thread owns the model, context, batch and sampler. Raw handles
/// never leave this module. All are nullable during partial initialization.
pub struct Engine<'a> {
    model: *mut llama_model,
    ctx: *mut llama_context,
    batch: *mut llama_batch_ext,
    sampler: *mut llama_sampler,
    vocab: *const llama_vocab,
    stop: &'a AtomicBool,
    position: i32,
    limit: i32,
    ready: bool,
}

impl<'a> Engine<'a> {
    pub fn load(file: &File, context: u32, stop: &'a AtomicBool) -> Result<Self> {
        if !(512..=8192).contains(&context) {
            return Err("invalid context");
        }
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get().min(8)) as i32;
        let path = CString::new(format!("/proc/self/fd/{}", file.as_raw_fd())).map_err(|_| "fd")?;
        static INIT: Once = Once::new();
        INIT.call_once(|| {
            // SAFETY: Initialize the process-wide CPU backend exactly once.
            // The callback ignores all arguments and lives for the process.
            unsafe {
                llama_log_set(Some(silent), null_mut());
                llama_backend_init();
            }
        });
        let mut engine = Self {
            model: null_mut(),
            ctx: null_mut(),
            batch: null_mut(),
            sampler: null_mut(),
            vocab: std::ptr::null(),
            stop,
            position: 0,
            limit: context as i32,
            ready: false,
        };
        // SAFETY: The verified fd and NUL-terminated path live through the
        // synchronous open. llama owns its mapping. Each acquired handle is
        // checked before use and released by Drop, including early returns.
        unsafe {
            let mut params = llama_model_default_params();
            params.n_gpu_layers = 0;
            params.load_mode = LLAMA_LOAD_MODE_MMAP;
            engine.model = llama_model_load_from_file(path.as_ptr(), params);
            if engine.model.is_null() {
                return Err("model load");
            }
            engine.vocab = llama_model_get_vocab(engine.model);
            if engine.vocab.is_null() {
                return Err("missing vocabulary");
            }
            let mut config = llama_context_default_params();
            config.n_ctx = context;
            config.n_batch = 256;
            config.n_ubatch = 256;
            config.n_threads = threads;
            config.n_threads_batch = threads;
            config.offload_kqv = false;
            config.op_offload = false;
            config.abort_callback = Some(abort);
            config.abort_callback_data = std::ptr::from_ref(stop).cast_mut().cast();
            engine.ctx = llama_init_from_model(engine.model, config);
            if engine.ctx.is_null() || llama_get_memory(engine.ctx).is_null() {
                return Err("context");
            }
            engine.batch = llama_batch_ext_init(engine.ctx);
            engine.sampler = llama_sampler_init_greedy();
            if engine.batch.is_null() || engine.sampler.is_null() {
                return Err("sampler or batch");
            }
        }
        Ok(engine)
    }

    pub fn reset(&mut self) {
        // SAFETY: Exclusive owner of initialized CPU objects. No native work is
        // outstanding. Clear positions and recurrent state before each prompt.
        unsafe {
            llama_memory_clear(llama_get_memory(self.ctx), true);
            llama_sampler_reset(self.sampler);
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
        for chunk in tokens.chunks(256) {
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
                if !llama_batch_ext_set_output_logits(self.batch, chunk.len() as i32 - 1, true)
                    || llama_process(self.ctx, LLAMA_PROCESS_TYPE_DECODE, self.batch) != 0
                {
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
        // SAFETY: Successful decode requested logits for the final token.
        // The sampler and vocab refer to this same live model. llama writes
        // at most capacity bytes and does not retain the buffer.
        unsafe {
            let id = llama_sampler_sample(self.sampler, self.ctx, -1);
            if id < 0 {
                return Err("sample");
            }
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
            if !self.sampler.is_null() {
                llama_sampler_free(self.sampler);
            }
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
