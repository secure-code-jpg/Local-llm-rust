#![forbid(unsafe_code)]
//! Host-only generation. The SDK consumes these bindings and the same staged headers.
fn main() -> Result<(), Box<dyn std::error::Error>> {
    bindgen::Builder::default()
        .header("crates/engine-sys/src/measure.h")
        .clang_arg("-Inative/llama/include")
        .allowlist_function("local_measure")
        .allowlist_function("ggml_backend_(reg_(by_name|dev_count|dev_get)|dev_(type|description|memory))")
        .clang_arg("-Inative/llama/ggml/include")
        .allowlist_function("llama_(backend_(init|free)|log_set|n_ctx|synchronize|model_(default_params|load_from_file|free|get_vocab|n_layer_nextn)|context_default_params|init_from_model|free|get_memory|memory_clear|tokenize|token_to_piece|vocab_is_eog|sampler_(init_greedy|sample|reset|free)|batch_ext_(init|free|clear|add_token|set_pos|set_output_logits)|process)")
        .allowlist_var("LLAMA_(PROCESS_TYPE_DECODE|LOAD_MODE_(MMAP|NONE)|FLASH_ATTN_TYPE_AUTO)")
        .prepend_enum_name(false)
        .generate_comments(false)
        .derive_debug(false)
        .layout_tests(false)
        .generate()?
        .write_to_file("native/bindings.rs")?;
    Ok(())
}
