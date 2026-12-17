#![forbid(unsafe_code)]
mod catalog;

use std::{env, fs, path::Path};

fn main() -> std::io::Result<()> {
    println!("cargo::rerun-if-changed=../../catalog");
    let json = fs::read_to_string("../../catalog/models.json")?;
    let table = catalog::generate(&json, Path::new("../../catalog/pointers"))?;
    fs::write(
        Path::new(&env::var("OUT_DIR").map_err(std::io::Error::other)?).join("models.rs"),
        table,
    )
}
