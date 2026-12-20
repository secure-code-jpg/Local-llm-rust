#![forbid(unsafe_code)]
fn main() -> std::io::Result<()> {
    let dir = std::env::current_dir()?.join("../../native/build/lib");
    println!("cargo::rustc-link-search=native={}", dir.display());
    for (bin, registry) in [("local-llm-cpu", "ggml-host"), ("local-llm-vulkan", "ggml")] {
        let link = |lib: &str| {
            println!("cargo::rerun-if-changed={}/lib{lib}.a", dir.display());
            println!("cargo::rustc-link-arg-bin={bin}=-l{lib}");
        };
        for lib in ["measure", "llama", registry, "ggml-cpu"] {
            link(lib);
        }
        if bin == "local-llm-vulkan" {
            link("ggml-vulkan");
            link("shaderc_combined");
            println!("cargo::rustc-link-arg-bin={bin}=-lvulkan");
        }
        link("ggml-base");
        println!("cargo::rustc-link-arg-bin={bin}=-lstdc++");
    }
    Ok(())
}
