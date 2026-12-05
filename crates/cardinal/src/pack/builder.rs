use anyhow::{Context, Result};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

use super::metadata::{FileEntry, Manifest, PackMeta};

/// Build a .ccpack file from a directory
///
/// # Arguments
/// * `input_dir` - Path to the directory containing pack.toml, cards/, scripts/, etc.
/// * `output_file` - Path where the .ccpack file will be written
///
/// # Returns
/// Result indicating success or detailed error
///
/// Entries are sorted and archived with fixed metadata. The generated manifest
/// records the size and SHA-256 of the bytes written for each file.
pub fn build_pack<P: AsRef<Path>, Q: AsRef<Path>>(input_dir: P, output_file: Q) -> Result<()> {
    let input_dir = input_dir.as_ref().canonicalize().with_context(|| {
        format!(
            "Failed to resolve input directory {}",
            input_dir.as_ref().display()
        )
    })?;
    let output_file = output_file.as_ref();
    let output_name = output_file
        .file_name()
        .context("Expected an output file name")?;
    let parent = output_file
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let parent = parent
        .canonicalize()
        .with_context(|| format!("Failed to resolve output directory {}", parent.display()))?;
    let output_path = parent.join(output_name);
    let output_path = if output_path.is_symlink() {
        output_path.canonicalize()?
    } else {
        output_path
    };

    let mut paths = collect_files(&input_dir, &output_path)?;
    paths.sort();
    let mut files = Vec::with_capacity(paths.len());
    let mut pack_meta: Option<PackMeta> = None;
    let mut options = tempfile::Builder::new();
    options.prefix(".cardinal-pack-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = match fs::metadata(&output_path) {
            Ok(metadata) => metadata.permissions().mode() & 0o777,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => 0o666,
            Err(err) => return Err(err.into()),
        };
        options.permissions(fs::Permissions::from_mode(mode));
    }
    let mut staging = options.tempfile_in(
        output_path
            .parent()
            .context("Expected an output directory")?,
    )?;
    let encoder = zstd::Encoder::new(staging.as_file_mut(), 3)?;
    let mut tar = tar::Builder::new(encoder);

    for path in paths {
        let full_path = input_dir.join(&path);
        let content = fs::read(&full_path)
            .with_context(|| format!("Failed to read {}", full_path.display()))?;
        if path == Path::new("pack.toml") {
            let metadata = std::str::from_utf8(&content).context("pack.toml is not UTF-8")?;
            pack_meta = Some(toml::from_str(metadata).context("Failed to parse pack.toml")?);
        }
        let name = path
            .to_str()
            .context("Pack paths must be UTF-8")?
            .replace(std::path::MAIN_SEPARATOR, "/");
        super::validate_pack_path(&name)?;
        append_file(&mut tar, &name, &content)
            .with_context(|| format!("Failed to archive {}", path.display()))?;
        files.push(FileEntry {
            path: name,
            size: content.len() as u64,
            sha256: format!("{:x}", Sha256::digest(&content)),
        });
    }

    let manifest = Manifest {
        pack: pack_meta
            .with_context(|| format!("pack.toml not found in {}", input_dir.display()))?,
        files,
    };
    let manifest_toml =
        toml::to_string_pretty(&manifest).context("Failed to serialize manifest")?;
    append_file(&mut tar, "manifest.toml", manifest_toml.as_bytes())?;
    tar.into_inner()?.finish()?;
    staging
        .persist(&output_path)
        .with_context(|| format!("Failed to write output file {}", output_file.display()))?;

    println!("✓ Pack built successfully: {}", output_file.display());
    println!("  Pack ID: {}", manifest.pack.pack_id);
    println!("  Version: {}", manifest.pack.version);
    println!("  Files: {}", manifest.files.len());

    Ok(())
}

/// Collect all files from the input directory, excluding unwanted files
fn collect_files(input_dir: &Path, output_path: &Path) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();

    for entry in WalkDir::new(input_dir)
        .min_depth(1)
        .into_iter()
        .filter_entry(|e| !is_excluded(e))
    {
        let entry = entry.context("Failed to read directory entry")?;

        if entry.file_type().is_dir()
            || entry.path() == output_path
            || (entry.file_type().is_symlink()
                && entry.path().canonicalize().is_ok_and(|path| path.as_path() == output_path))
        {
            continue;
        }

        // Get relative path
        let relative_path = entry
            .path()
            .strip_prefix(input_dir)
            .context("Failed to compute relative path")?
            .to_path_buf();

        if relative_path == Path::new("manifest.toml") {
            continue;
        }
        anyhow::ensure!(
            entry.file_type().is_file(),
            "Expected a regular file at {}",
            entry.path().display()
        );
        files.push(relative_path);
    }

    Ok(files)
}

/// Check if a directory entry should be excluded
fn is_excluded(entry: &walkdir::DirEntry) -> bool {
    let name = entry.file_name().to_string_lossy();

    // Exclude hidden files and directories
    if name.starts_with('.') {
        return true;
    }

    // Exclude common editor/build artifacts
    let excluded_names = [
        "node_modules",
        "target",
        "dist",
        "build",
        "__pycache__",
        ".DS_Store",
        "Thumbs.db",
    ];

    if excluded_names.contains(&name.as_ref()) {
        return true;
    }

    // Exclude backup files
    if name.ends_with('~') || name.ends_with(".bak") || name.ends_with(".swp") {
        return true;
    }

    false
}

/// Pack entries are data files. Their headers depend only on the path and contents.
fn append_file<W: Write>(archive: &mut tar::Builder<W>, path: &str, bytes: &[u8]) -> Result<()> {
    let mut header = tar::Header::new_gnu();
    header.set_entry_type(tar::EntryType::Regular);
    header.set_uid(0);
    header.set_gid(0);
    header.set_mode(0o644);
    header.set_size(bytes.len() as u64);
    archive.append_data(&mut header, path, bytes)?;
    Ok(())
}
