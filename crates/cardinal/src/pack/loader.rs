use anyhow::{Context, Result};
use std::collections::HashMap;
use std::fs::File;
use std::io::{Cursor, Read};
use std::path::Path;

use super::metadata::Manifest;

/// Load a .ccpack file into memory and return the manifest and file contents
///
/// # Arguments
/// * `ccpack_path` - Path to the .ccpack file
///
/// # Returns
/// A tuple of (Manifest, HashMap<path, content_bytes>)
pub fn load_pack<P: AsRef<Path>>(ccpack_path: P) -> Result<(Manifest, HashMap<String, Vec<u8>>)> {
    let (manifest, data) = read_archive(ccpack_path.as_ref())?;
    let mut files = HashMap::new();
    for entry in tar::Archive::new(&data[..]).entries()? {
        let mut entry = entry?;
        let path =
            String::from_utf8(entry.path_bytes().into_owned()).context("Invalid pack path")?;
        let mut content = Vec::new();
        entry
            .read_to_end(&mut content)
            .with_context(|| format!("Failed to read content of {}", path))?;
        files.insert(path, content);
    }
    Ok((manifest, files))
}

/// Validate the same archive bytes that the caller will load or extract.
fn read_archive(path: &Path) -> Result<(Manifest, Vec<u8>)> {
    let file =
        File::open(path).with_context(|| format!("Failed to open pack {}", path.display()))?;
    let data = zstd::decode_all(file).context("Failed to decompress pack file with zstd")?;
    let mut manifest_text = None;
    let mut archive = tar::Archive::new(Cursor::new(&data));
    for entry in archive.entries_with_seek()? {
        let mut entry = entry?;
        let path = entry.path_bytes();
        let path = std::str::from_utf8(&path).context("Pack paths must be UTF-8")?;
        super::validate_pack_path(path)?;
        anyhow::ensure!(
            entry.header().entry_type().is_file(),
            "Expected a regular file at {path}"
        );
        if path == "manifest.toml" {
            let mut content = String::new();
            entry
                .read_to_string(&mut content)
                .context("Failed to read manifest.toml")?;
            manifest_text = Some(content);
        }
    }
    let text = manifest_text.context("manifest.toml not found in pack")?;
    let manifest = toml::from_str(&text).context("Failed to parse manifest.toml")?;
    Ok((manifest, data))
}

/// List the contents of a .ccpack file
///
/// # Arguments
/// * `ccpack_path` - Path to the .ccpack file
///
/// Prints information about the pack to stdout
pub fn list_pack<P: AsRef<Path>>(ccpack_path: P) -> Result<()> {
    let ccpack_path = ccpack_path.as_ref();

    let (manifest, _files) = load_pack(ccpack_path)
        .with_context(|| format!("Failed to load pack {}", ccpack_path.display()))?;

    println!("Pack: {}", manifest.pack.pack_id);
    println!("Version: {}", manifest.pack.version);

    if let Some(name) = &manifest.pack.name {
        println!("Name: {}", name);
    }

    if let Some(desc) = &manifest.pack.description {
        println!("Description: {}", desc);
    }

    if !manifest.pack.dependencies.is_empty() {
        println!("Dependencies:");
        for dep in &manifest.pack.dependencies {
            println!("  - {}", dep);
        }
    }

    println!();
    println!("Files ({}):", manifest.files.len());

    for file_entry in &manifest.files {
        println!(
            "  {} ({} bytes, sha256: {})",
            file_entry.path, file_entry.size, file_entry.sha256
        );
    }

    Ok(())
}

/// Unpack a .ccpack file to a directory
///
/// # Arguments
/// * `ccpack_path` - Path to the .ccpack file
/// * `output_dir` - Directory where files will be extracted
///
/// Extracts all files from the pack to the output directory
pub fn unpack_pack<P: AsRef<Path>, Q: AsRef<Path>>(ccpack_path: P, output_dir: Q) -> Result<()> {
    let ccpack_path = ccpack_path.as_ref();
    let output_dir = output_dir.as_ref();

    let (_manifest, data) = read_archive(ccpack_path)
        .with_context(|| format!("Failed to load pack {}", ccpack_path.display()))?;
    let mut archive = tar::Archive::new(&data[..]);
    archive.set_preserve_mtime(false);
    archive.set_mask(0o133); // Pack assets are data files.
    archive
        .unpack(output_dir)
        .with_context(|| format!("Failed to unpack into {}", output_dir.display()))?;

    println!("✓ Pack unpacked to: {}", output_dir.display());

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pack::builder::build_pack;
    use std::fs;
    use std::time::{Duration, SystemTime};

    #[test]
    fn rebuilding_in_place_after_a_timestamp_change_is_byte_identical() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join(".pack-source");
        fs::create_dir_all(root.join("cards")).unwrap();
        fs::write(root.join("pack.toml"), "pack_id = 'demo'\nversion = '1'\n").unwrap();
        let card = root.join("cards/demo.toml");
        fs::write(&card, "name = 'Demo'").unwrap();

        let output = root.join("demo.ccpack");
        build_pack(&root, &output).unwrap();
        let first = fs::read(&output).unwrap();
        File::options()
            .write(true)
            .open(&card)
            .unwrap()
            .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000))
            .unwrap();
        build_pack(&root, &output).unwrap();
        assert_eq!(fs::read(&output).unwrap(), first);

        let (manifest, files) = load_pack(&output).unwrap();
        assert_eq!(manifest.pack.pack_id, "demo");
        assert_eq!(manifest.files.len(), 2);
        assert_eq!(files.len(), 3);
        assert_eq!(files["cards/demo.toml"], b"name = 'Demo'");
        assert!(files.contains_key("pack.toml"));
        assert!(files.contains_key("manifest.toml"));

        fs::write(root.join("pack.toml"), "invalid metadata").unwrap();
        assert!(build_pack(&root, &output).is_err());
        assert_eq!(fs::read(output).unwrap(), first);
    }

    #[test]
    fn shipped_pack_can_be_unpacked_rebuilt_and_unpacked_again() {
        let temp = tempfile::tempdir().unwrap();
        let source =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/example-pack.ccpack");
        let (_, original) = load_pack(&source).unwrap();
        let unpacked = temp.path().join("source");
        unpack_pack(&source, &unpacked).unwrap();
        for (path, contents) in &original {
            assert_eq!(&fs::read(unpacked.join(path)).unwrap(), contents);
        }

        let rebuilt = temp.path().join("rebuilt.ccpack");
        build_pack(&unpacked, &rebuilt).unwrap();
        let (manifest, files) = load_pack(&rebuilt).unwrap();
        assert!(
            manifest
                .files
                .iter()
                .all(|file| file.path != "manifest.toml")
        );
        assert_eq!(files.len(), original.len());
        fs::write(unpacked.join("keep.txt"), "keep").unwrap();
        fs::remove_file(unpacked.join("pack.toml")).unwrap();
        fs::hard_link(unpacked.join("keep.txt"), unpacked.join("pack.toml")).unwrap();
        unpack_pack(&rebuilt, &unpacked).unwrap();
        for (path, contents) in files {
            assert_eq!(fs::read(unpacked.join(path)).unwrap(), contents);
        }
        assert_eq!(fs::read(unpacked.join("keep.txt")).unwrap(), b"keep");
    }

    #[test]
    fn pack_paths_must_be_relative_file_names() {
        assert!(crate::pack::validate_pack_path("cards/ice mage.toml").is_ok());
        for path in [
            "",
            ".",
            "..",
            "/cards",
            "C:/cards",
            "cards/../scripts",
            "cards/",
        ] {
            assert!(crate::pack::validate_pack_path(path).is_err(), "{path:?}");
        }
    }
}
