//! Generates the bundledDocs/source snapshot table at compile time.
//!
//! The whitelist mirrors the `go:embed` directives in the Go
//! `source_commands.go`, plus the Rust workspace files, so
//! `axctl docs`, `axctl skill` and `axctl source` keep working from a
//! standalone binary with no checkout present.

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

/// Root files embedded verbatim.
const ROOT_FILES: &[&str] = &[
    "SKILL.md",
    "README.md",
    "LICENSE",
    "Makefile",
    "flake.nix",
    "flake.lock",
    "install.sh",
    "Cargo.toml",
    "Cargo.lock",
];

/// Directories embedded recursively (files only, sorted by path).
const EMBED_DIRS: &[&str] = &["docs", "crates"];

fn collect_files(root: &Path, rel: &Path, out: &mut BTreeSet<PathBuf>) {
    let full = root.join(rel);
    let meta = match fs::metadata(&full) {
        Ok(meta) => meta,
        Err(_) => return,
    };
    if meta.is_file() {
        out.insert(rel.to_path_buf());
        return;
    }
    if meta.is_dir() {
        if let Ok(entries) = fs::read_dir(&full) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                if name == ".git" {
                    continue;
                }
                collect_files(root, &rel.join(name), out);
            }
        }
    }
}

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let root = manifest_dir.join("../..");
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let dest_root = out_dir.join("bundled");
    let _ = fs::remove_dir_all(&dest_root);
    fs::create_dir_all(&dest_root).unwrap();

    for watched in ["docs", "crates"] {
        println!("cargo:rerun-if-changed={}", root.join(watched).display());
    }
    for file in ROOT_FILES {
        println!("cargo:rerun-if-changed={}", root.join(file).display());
    }
    println!("cargo:rerun-if-changed={}", root.join("build.rs").display());

    let mut files = BTreeSet::new();
    for file in ROOT_FILES {
        files.insert(PathBuf::from(file));
    }
    for dir in EMBED_DIRS {
        collect_files(&root, Path::new(dir), &mut files);
    }

    // Sort by slash-string path, not PathBuf component order: the
    // generated table is binary-searched with plain string comparison.
    let mut sorted: Vec<PathBuf> = files.into_iter().collect();
    sorted.sort_by(|a, b| a.to_string_lossy().cmp(&b.to_string_lossy()));
    sorted.dedup();

    let mut code = String::from("pub static BUNDLED_FILES: &[(&str, &[u8])] = &[\n");
    for rel in &sorted {
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        let src = root.join(rel);
        let dest = dest_root.join(rel);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::copy(&src, &dest).unwrap();
        code.push_str(&format!(
            "    ({rel_str:?}, include_bytes!({:?})),\n",
            dest.to_string_lossy()
        ));
    }
    code.push_str("];\n");
    fs::write(out_dir.join("bundled_files.rs"), code).unwrap();
}
