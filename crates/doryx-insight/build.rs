//! Embeds the checked datasets when their files exist: `data/ini-hints.json` (the INI tab's
//! hints), `data/keymap-schema.json` («Карта клавиш»: which mod file holds which hotkey) and
//! `data/crash-signatures.json` («База известных вылетов»). The
//! datasets are written and fact-checked separately; until a file is there the crate builds
//! without it (`EMBEDDED` is `None`): the INI tab shows «Описания нет» for every key, the key map
//! shows only the self-describing sources (the game's controlmap.txt and MCM Helper).

use std::path::Path;

fn embed(manifest: &str, out_dir: &str, data: &str, out: &str) {
    let file = Path::new(manifest).join("data").join(data);
    let target = Path::new(out_dir).join(out);
    let code = if file.is_file() {
        println!("cargo:rerun-if-changed=data/{data}");
        format!(
            "/// The embedded `data/{data}`.\npub const EMBEDDED: Option<&str> = Some(include_str!({:?}));\n",
            file.display().to_string()
        )
    } else {
        format!("/// `data/{data}` was not there at build time.\npub const EMBEDDED: Option<&str> = None;\n")
    };
    let _ = std::fs::write(target, code);
}

fn main() {
    // The folder, not the file: a file that does not exist yet would rerun this every build.
    println!("cargo:rerun-if-changed=data");
    let manifest = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default();
    let out_dir = std::env::var("OUT_DIR").unwrap_or_default();
    embed(&manifest, &out_dir, "ini-hints.json", "ini_hints_data.rs");
    embed(&manifest, &out_dir, "keymap-schema.json", "keymap_schema_data.rs");
    embed(&manifest, &out_dir, "crash-signatures.json", "crash_signatures_data.rs");
}
