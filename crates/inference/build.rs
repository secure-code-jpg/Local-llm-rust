#![forbid(unsafe_code)]
fn main() -> std::io::Result<()> {
    let dir = std::env::current_dir()?.join("../../native/build/lib");
    println!("cargo::rustc-link-search=native={}", dir.display());
    for lib in ["llama", "ggml", "ggml-cpu", "ggml-base"] {
        println!("cargo::rerun-if-changed={}/lib{lib}.a", dir.display());
        println!("cargo::rustc-link-arg-bin=local-llm-cpu=-l{lib}");
    }
    println!("cargo::rustc-link-arg-bin=local-llm-cpu=-lstdc++");
    Ok(())
}
