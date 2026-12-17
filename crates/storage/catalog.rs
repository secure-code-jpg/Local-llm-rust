use serde::Deserialize;
use std::{fs, io, path::Path};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Catalog<'a> {
    schema_version: u32,
    default_model: &'a str,
    #[serde(borrow)]
    models: [Entry<'a>; 4],
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry<'a> {
    id: &'a str,
    name: &'a str,
    upstream: &'a str,
    repository: &'a str,
    filename: &'a str,
    revision: &'a str,
    bytes: u64,
    sha256: &'a str,
    quantization: &'a str,
    #[serde(borrow)]
    defaults: Defaults<'a>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Defaults<'a> {
    context_tokens: u32,
    max_new_tokens: u32,
    thinking: &'a str,
}

fn hex(value: &str, length: usize) -> bool {
    value.len() == length
        && value
            .bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

pub fn generate(json: &str, pointers: &Path) -> io::Result<String> {
    let catalog: Catalog = serde_json::from_str(json)?;
    if catalog.schema_version != 1 || catalog.default_model != "medium" {
        return Err(io::ErrorKind::InvalidData.into());
    }

    // Fixed order matches index(). Never interpolate provider text as Rust syntax.
    let approved = [
        (
            "fast",
            "Qwen3.5-0.8B",
            "Qwen/Qwen3.5-0.8B",
            "unsloth/Qwen3.5-0.8B-GGUF",
            "Qwen3.5-0.8B-Q4_K_M.gguf",
        ),
        (
            "search",
            "Lucy 1.7B",
            "Menlo/Lucy",
            "mradermacher/Lucy-GGUF",
            "Lucy.Q4_K_M.gguf",
        ),
        (
            "medium",
            "Qwen3.5-4B",
            "Qwen/Qwen3.5-4B",
            "unsloth/Qwen3.5-4B-GGUF",
            "Qwen3.5-4B-Q4_K_M.gguf",
        ),
        (
            "large",
            "Qwen3.5-9B",
            "Qwen/Qwen3.5-9B",
            "unsloth/Qwen3.5-9B-GGUF",
            "Qwen3.5-9B-Q4_K_M.gguf",
        ),
    ];
    let mut table = String::from("[\n");
    for (index, (entry, identity)) in catalog.models.iter().zip(approved).enumerate() {
        let Entry {
            id,
            name,
            upstream,
            repository,
            filename,
            revision,
            bytes,
            sha256,
            quantization,
            ref defaults,
        } = *entry;
        let Defaults {
            context_tokens,
            max_new_tokens,
            thinking,
        } = *defaults;
        if (id, name, upstream, repository, filename) != identity
            || quantization != "Q4_K_M"
            || !hex(revision, 40)
            || !hex(sha256, 64)
            || !(1..=8 * 1024 * 1024 * 1024).contains(&bytes)
            || catalog.models[..index].iter().any(|m| m.sha256 == sha256)
            || !(512..=8192).contains(&context_tokens)
            || !(1..=4096).contains(&max_new_tokens)
            || max_new_tokens >= context_tokens
        {
            return Err(io::Error::other("invalid model pin or defaults"));
        }
        let thinking = match thinking {
            "off" => "Off",
            "on" => "On",
            "model_default" => "ModelDefault",
            _ => return Err(io::ErrorKind::InvalidData.into()),
        };
        let pointer = fs::read_to_string(pointers.join(format!("{id}-{revision}.lfs")))?;
        if pointer
            != format!(
                "version https://git-lfs.github.com/spec/v1\noid sha256:{sha256}\nsize {bytes}\n"
            )
        {
            return Err(io::Error::other(
                "model pin differs from reviewed LFS pointer",
            ));
        }
        let mut digest = [0; 32];
        for (byte, pair) in digest.iter_mut().zip(sha256.as_bytes().as_chunks::<2>().0) {
            *byte = u8::from_str_radix(
                str::from_utf8(pair).map_err(|_| io::ErrorKind::InvalidData)?,
                16,
            )
            .map_err(|_| io::ErrorKind::InvalidData)?;
        }
        table.push_str(&format!("Artifact {{ name: {name:?}, upstream: {upstream:?}, repository: {repository:?},
            filename: {filename:?}, revision: {revision:?}, bytes: {bytes}, sha256: {digest:?},
            context_tokens: {context_tokens}, max_new_tokens: {max_new_tokens}, thinking: Thinking::{thinking} }},\n"));
    }
    table.push(']');
    Ok(table)
}
