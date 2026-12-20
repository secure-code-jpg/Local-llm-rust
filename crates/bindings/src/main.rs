#![forbid(unsafe_code)]
//! Host-only generation. The SDK consumes these bindings and the same staged headers.
fn main() -> Result<(), Box<dyn std::error::Error>> {
    bindgen::Builder::default()
        .header("native/llama/include/llama.h")
        .clang_arg("-Inative/llama/ggml/include")
        .allowlist_function("llama_(backend_(init|free)|log_set|model_(default_params|load_from_file|free|get_vocab)|context_default_params|init_from_model|free|get_memory|memory_clear|tokenize|token_to_piece|vocab_is_eog|sampler_(init_greedy|sample|reset|free)|batch_ext_(init|free|clear|add_token|set_pos|set_output_logits)|process)")
        .allowlist_var("LLAMA_(PROCESS_TYPE_DECODE|LOAD_MODE_MMAP)")
        .prepend_enum_name(false)
        .generate_comments(false)
        .derive_debug(false)
        .layout_tests(false)
        .generate()?
        .write_to_file("native/bindings.rs")?;
    Ok(())
}
