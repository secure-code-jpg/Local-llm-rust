#![forbid(unsafe_code)]
#[path = "../catalog.rs"]
mod catalog;

use std::path::Path;
use storage::{ModelId::*, Settings, artifact};

#[test]
fn reviewed_pointers_and_catalog_are_one_offline_input() -> std::io::Result<()> {
    let source = include_str!("../../../catalog/models.json");
    let pointers = Path::new("../../catalog/pointers");
    catalog::generate(source, pointers)?;
    assert_eq!(
        [Fast, Search, Medium, Large]
            .map(|id| artifact(id).bytes)
            .iter()
            .sum::<u64>(),
        10_061_386_784
    );
    assert_eq!(artifact(Settings::default().selected).name, "Qwen3.5-4B");
    for (field, value) in [
        ("id", "search"),
        ("revision", &"a".repeat(40)),
        ("filename", "../other.gguf"),
        ("repository", "other/repo"),
        ("sha256", &"0".repeat(64)),
        ("sha256", ""),
    ] {
        let mut json: serde_json::Value = serde_json::from_str(source)?;
        json["models"][0][field] = value.into();
        assert!(catalog::generate(&json.to_string(), pointers).is_err());
    }
    for change in [
        source.replace("532517120", "532517119"),
        source.replace("2048", "0"),
        source.replace("schema_version", "unrecognized"),
    ] {
        assert!(catalog::generate(&change, pointers).is_err());
    }
    Ok(())
}
