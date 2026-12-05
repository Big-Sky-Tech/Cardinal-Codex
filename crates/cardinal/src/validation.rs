//! Validation module for Cardinal Codex
//!
//! This module provides validation functionality for:
//! - Rules TOML files
//! - Card TOML files
//! - Rhai scripts
//! - Pack directories
//!
//! All validation functions return detailed error messages to help users
//! identify and fix issues.

use anyhow::{Context, Result};
use std::collections::HashMap;
use std::path::Path;

use crate::pack::metadata::PackMeta;
use crate::rules::card_loader::{
    load_cards_from_dir_with_paths, load_cards_from_file, validate_unique_card_ids,
};
use crate::rules::schema::{CardDef, Ruleset};

/// Validation result with detailed diagnostics
#[derive(Debug)]
pub struct ValidationResult {
    pub is_valid: bool,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

impl ValidationResult {
    pub fn new() -> Self {
        Self {
            is_valid: true,
            errors: Vec::new(),
            warnings: Vec::new(),
        }
    }

    pub fn add_error(&mut self, error: String) {
        self.errors.push(error);
        self.is_valid = false;
    }

    pub fn add_warning(&mut self, warning: String) {
        self.warnings.push(warning);
    }

    pub fn merge(&mut self, other: ValidationResult) {
        self.errors.extend(other.errors);
        self.warnings.extend(other.warnings);
        if !other.is_valid {
            self.is_valid = false;
        }
    }
}

impl Default for ValidationResult {
    fn default() -> Self {
        Self::new()
    }
}

fn diagnostic(path: &Path, field: &str, message: impl std::fmt::Display) -> String {
    format!("{} ({}: {})", message, path.display(), field)
}

fn duplicate_card_diagnostic(cards: &[CardDef], locations: &[String]) -> Option<String> {
    let error = validate_unique_card_ids(cards).err()?;
    let mut seen = HashMap::new();
    for (index, card) in cards.iter().enumerate() {
        if let Some(first) = seen.insert(&card.id, index) {
            return Some(format!(
                "Card ID validation failed: {} ({} and {})",
                error, locations[first], locations[index]
            ));
        }
    }
    None
}

/// Validate a rules.toml file
pub fn validate_rules<P: AsRef<Path>>(path: P) -> Result<ValidationResult> {
    let path = path.as_ref();
    let mut result = ValidationResult::new();

    // Check file exists
    if !path.exists() {
        result.add_error(format!("Rules file not found: {}", path.display()));
        return Ok(result);
    }

    // Try to load and parse
    let content = std::fs::read_to_string(path)
        .with_context(|| format!("Failed to read rules file: {}", path.display()))?;

    let ruleset: Ruleset = match toml::from_str(&content) {
        Ok(r) => r,
        Err(e) => {
            result.add_error(format!(
                "Failed to parse rules TOML ({}): {}",
                path.display(),
                e
            ));
            return Ok(result);
        }
    };

    // Validate game metadata
    if ruleset.game.name.is_empty() {
        result.add_error(diagnostic(path, "game.name", "Game name cannot be empty"));
    }

    // Validate phases
    if ruleset.turn.phases.is_empty() {
        result.add_error(diagnostic(
            path,
            "turn.phases",
            "At least one phase must be defined",
        ));
    } else {
        let mut phase_ids = HashMap::new();
        for (index, phase) in ruleset.turn.phases.iter().enumerate() {
            if phase.id.is_empty() {
                result.add_error(diagnostic(
                    path,
                    &format!("turn.phases[{}].id", index),
                    "Phase ID cannot be empty",
                ));
            }
            if let Some(first) = phase_ids.get(&phase.id) {
                result.add_error(diagnostic(
                    path,
                    &format!("turn.phases[{}].id and turn.phases[{}].id", first, index),
                    format!("Duplicate phase ID: {}", phase.id),
                ));
            } else {
                phase_ids.insert(&phase.id, index);
            }
            if phase.steps.is_empty() {
                result.add_warning(diagnostic(
                    path,
                    &format!("turn.phases[{}].steps", index),
                    format!("Phase '{}' has no steps", phase.id),
                ));
            }
        }
    }

    // Validate zones
    if ruleset.zones.is_empty() {
        result.add_error(diagnostic(
            path,
            "zones",
            "At least one zone must be defined",
        ));
    } else {
        let mut zone_ids = HashMap::new();
        for (index, zone) in ruleset.zones.iter().enumerate() {
            if zone.id.is_empty() {
                result.add_error(diagnostic(
                    path,
                    &format!("zones[{}].id", index),
                    "Zone ID cannot be empty",
                ));
            }
            if let Some(first) = zone_ids.get(&zone.id) {
                result.add_error(diagnostic(
                    path,
                    &format!("zones[{}].id and zones[{}].id", first, index),
                    format!("Duplicate zone ID: {}", zone.id),
                ));
            } else {
                zone_ids.insert(&zone.id, index);
            }
        }
    }

    // Validate starting life
    if ruleset.players.starting_life == 0 {
        result.add_warning(diagnostic(
            path,
            "players.starting_life",
            "Starting life is 0",
        ));
    }

    Ok(result)
}

/// Validate a card TOML file
pub fn validate_card<P: AsRef<Path>>(path: P) -> Result<ValidationResult> {
    let path = path.as_ref();
    let mut result = ValidationResult::new();

    // Check file exists
    if !path.exists() {
        result.add_error(format!("Card file not found: {}", path.display()));
        return Ok(result);
    }

    // Try to load and parse
    let content = std::fs::read_to_string(path)
        .with_context(|| format!("Failed to read card file: {}", path.display()))?;

    let card: CardDef = match toml::from_str(&content) {
        Ok(c) => c,
        Err(e) => {
            result.add_error(format!(
                "Failed to parse card TOML ({}): {}",
                path.display(),
                e
            ));
            return Ok(result);
        }
    };

    // Validate card fields
    if card.id.is_empty() {
        result.add_error(diagnostic(path, "id", "Card ID cannot be empty"));
    }

    if card.name.is_empty() {
        result.add_error(diagnostic(path, "name", "Card name cannot be empty"));
    }

    if card.card_type.is_empty() {
        result.add_error(diagnostic(path, "card_type", "Card type cannot be empty"));
    }

    // Note: Card types are config-driven in Cardinal, so we don't validate against
    // a hardcoded list. The game designer defines what card types are valid.

    // Check for script file if script_path is specified
    if let Some(script_path) = &card.script_path {
        if !script_path.is_empty() {
            // Check if script file exists relative to card file
            if let Some(card_dir) = path.parent() {
                let full_script_path = card_dir.join(script_path);
                if !full_script_path.exists() {
                    // Also try relative to card_dir parent (for cards/ subdirectory)
                    let alt_script_path = card_dir.parent()
                        .map(|p| p.join(script_path))
                        .unwrap_or_else(|| full_script_path.clone());
                    
                    if !alt_script_path.exists() {
                        result.add_warning(diagnostic(
                            path,
                            "script_path",
                            format!(
                                "Script file not found: {} (checked {} and {})",
                                script_path,
                                full_script_path.display(),
                                alt_script_path.display()
                            ),
                        ));
                    }
                }
            }
        }
    }

    Ok(result)
}

/// Validate a cards directory
pub fn validate_cards_dir<P: AsRef<Path>>(path: P) -> Result<ValidationResult> {
    let path = path.as_ref();
    let mut result = ValidationResult::new();

    // Check directory exists
    if !path.exists() {
        result.add_error(format!("Cards directory not found: {}", path.display()));
        return Ok(result);
    }

    if !path.is_dir() {
        result.add_error(format!("Path is not a directory: {}", path.display()));
        return Ok(result);
    }

    // Load cards from directory
    let loaded_cards = match load_cards_from_dir_with_paths(path) {
        Ok(c) => c,
        Err(e) => {
            result.add_error(format!("Failed to load cards: {:#}", e));
            return Ok(result);
        }
    };

    let (cards, paths): (Vec<_>, Vec<_>) = loaded_cards.into_iter().unzip();
    if cards.is_empty() {
        result.add_warning(format!("No card files found in directory: {}", path.display()));
        return Ok(result);
    }

    // Validate unique IDs
    let locations: Vec<_> = paths
        .iter()
        .map(|path| format!("{}: id", path.display()))
        .collect();
    if let Some(error) = duplicate_card_diagnostic(&cards, &locations) {
        result.add_error(error);
    }

    // Validate each card
    for (card, path) in cards.iter().zip(&paths) {
        if card.id.is_empty() {
            result.add_error(diagnostic(
                path,
                "id",
                format!("Card '{}' has empty ID", card.name),
            ));
        }
        if card.name.is_empty() {
            result.add_error(diagnostic(
                path,
                "name",
                format!("Card with ID '{}' has empty name", card.id),
            ));
        }
    }

    Ok(result)
}

/// Validate a cards.toml file
pub fn validate_cards_file<P: AsRef<Path>>(path: P) -> Result<ValidationResult> {
    let path = path.as_ref();
    let mut result = ValidationResult::new();

    // Check file exists
    if !path.exists() {
        result.add_error(format!("Cards file not found: {}", path.display()));
        return Ok(result);
    }

    // Load cards from file
    let cards = match load_cards_from_file(path) {
        Ok(c) => c,
        Err(e) => {
            result.add_error(format!("Failed to load cards: {:#}", e));
            return Ok(result);
        }
    };

    if cards.is_empty() {
        result.add_warning(format!("No cards defined in file: {}", path.display()));
        return Ok(result);
    }

    // Validate unique IDs
    let locations: Vec<_> = (0..cards.len())
        .map(|index| format!("{}: cards[{}].id", path.display(), index))
        .collect();
    if let Some(error) = duplicate_card_diagnostic(&cards, &locations) {
        result.add_error(error);
    }

    Ok(result)
}

/// Validate a Rhai script file
pub fn validate_script<P: AsRef<Path>>(path: P) -> Result<ValidationResult> {
    let path = path.as_ref();
    let mut result = ValidationResult::new();

    // Check file exists
    if !path.exists() {
        result.add_error(format!("Script file not found: {}", path.display()));
        return Ok(result);
    }

    // Read script content
    let content = std::fs::read_to_string(path)
        .with_context(|| format!("Failed to read script file: {}", path.display()))?;

    // Try to compile the script
    let engine = rhai::Engine::new();
    if let Err(e) = engine.compile(&content) {
        result.add_error(format!("Script compilation failed: {}", e));
    }

    // Check for empty script
    if content.trim().is_empty() {
        result.add_warning("Script file is empty".to_string());
    }

    Ok(result)
}

/// Validate a pack directory before building
pub fn validate_pack<P: AsRef<Path>>(path: P) -> Result<ValidationResult> {
    let path = path.as_ref();
    let mut result = ValidationResult::new();

    // Check directory exists
    if !path.exists() {
        result.add_error(format!("Pack directory not found: {}", path.display()));
        return Ok(result);
    }

    if !path.is_dir() {
        result.add_error(format!("Path is not a directory: {}", path.display()));
        return Ok(result);
    }

    // Check pack.toml exists
    let pack_toml_path = path.join("pack.toml");
    if !pack_toml_path.exists() {
        result.add_error("pack.toml not found in pack directory".to_string());
        return Ok(result);
    }

    // Validate pack.toml
    let pack_content = std::fs::read_to_string(&pack_toml_path)
        .with_context(|| format!("Failed to read pack.toml: {}", pack_toml_path.display()))?;

    let pack_meta: PackMeta = match toml::from_str(&pack_content) {
        Ok(p) => p,
        Err(e) => {
            result.add_error(format!(
                "Failed to parse pack.toml ({}): {}",
                pack_toml_path.display(),
                e
            ));
            return Ok(result);
        }
    };

    // Validate pack metadata
    if pack_meta.pack_id.is_empty() {
        result.add_error(diagnostic(&pack_toml_path, "pack_id", "pack_id cannot be empty"));
    }

    if pack_meta.version.is_empty() {
        result.add_error(diagnostic(&pack_toml_path, "version", "version cannot be empty"));
    }

    // Check for cards directory
    let cards_dir = path.join("cards");
    if cards_dir.exists() && cards_dir.is_dir() {
        let cards_result = validate_cards_dir(&cards_dir)?;
        result.merge(cards_result);
    } else {
        result.add_warning("No cards/ directory found in pack".to_string());
    }

    // Check for scripts directory
    let scripts_dir = path.join("scripts");
    if scripts_dir.exists() && scripts_dir.is_dir() {
        // Validate all .rhai files in scripts/
        let script_files = std::fs::read_dir(&scripts_dir)
            .with_context(|| format!("Failed to read scripts directory: {}", scripts_dir.display()))?;

        for entry in script_files {
            let entry = entry?;
            let script_path = entry.path();
            
            if script_path.extension().and_then(|s| s.to_str()) == Some("rhai") {
                let script_result = validate_script(&script_path)?;
                if !script_result.is_valid {
                    let filename = script_path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("<unknown>");
                    
                    result.add_error(format!(
                        "Script validation failed for {}: {}",
                        filename,
                        script_result.errors.join(", ")
                    ));
                }
            }
        }
    }

    Ok(result)
}

/// Print validation result to stdout
pub fn print_validation_result(result: &ValidationResult, context: &str) {
    if result.is_valid && result.errors.is_empty() && result.warnings.is_empty() {
        println!("✓ {} validation passed", context);
        return;
    }

    println!("\n{} Validation Report", context);
    println!("{}", "=".repeat(60));

    if !result.errors.is_empty() {
        println!("\n❌ Errors ({}):", result.errors.len());
        for (i, error) in result.errors.iter().enumerate() {
            println!("  {}. {}", i + 1, error);
        }
    }

    if !result.warnings.is_empty() {
        println!("\n⚠️  Warnings ({}):", result.warnings.len());
        for (i, warning) in result.warnings.iter().enumerate() {
            println!("  {}. {}", i + 1, warning);
        }
    }

    println!("\n{}", "=".repeat(60));
    if result.is_valid {
        println!("✓ Validation passed with {} warning(s)", result.warnings.len());
    } else {
        println!("❌ Validation failed with {} error(s)", result.errors.len());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(name: &str) -> Self {
            let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/validation-diagnostics")
                .join(format!("{}-{}", name, std::process::id()));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    #[test]
    fn diagnostics_rules_include_fields_and_duplicate_locations() {
        let dir = TestDir::new("rules");
        let path = dir.0.join("rules.toml");
        let mut rules: Ruleset =
            toml::from_str(include_str!("../tests/fixtures/rules_example.toml")).unwrap();
        rules.game.name.clear();
        rules.players.starting_life = 0;
        rules.turn.phases[1].id = rules.turn.phases[0].id.clone();
        rules.turn.phases[0].steps.clear();
        rules.zones[1].id = rules.zones[0].id.clone();
        fs::write(&path, toml::to_string(&rules).unwrap()).unwrap();

        let result = validate_rules(&path).unwrap();
        assert!(!result.is_valid);
        for field in [
            "game.name",
            "turn.phases[0].id and turn.phases[1].id",
            "zones[0].id and zones[1].id",
        ] {
            assert!(
                result.errors.iter().any(|e| e.contains(field)
                    && e.contains(&path.display().to_string())),
                "{field}: {:?}",
                result.errors
            );
        }
        for field in ["turn.phases[0].steps", "players.starting_life"] {
            assert!(
                result.warnings.iter().any(|e| e.contains(field)
                    && e.contains(&path.display().to_string())),
                "{field}: {:?}",
                result.warnings
            );
        }
    }

    #[test]
    fn diagnostics_card_and_pack_fields_include_paths() {
        let dir = TestDir::new("card-pack");
        let card = dir.0.join("card.toml");
        fs::write(
            &card,
            "id = \"\"\nname = \"\"\ncard_type = \"\"\nscript_path = \"missing.rhai\"\n",
        )
        .unwrap();
        let result = validate_card(&card).unwrap();
        for field in ["id", "name", "card_type"] {
            assert!(
                result.errors.iter().any(|e| e.contains(&format!("{}: {}", card.display(), field))),
                "{field}: {:?}",
                result.errors
            );
        }
        assert!(result.warnings[0].contains(&format!("{}: script_path", card.display())));

        let pack = dir.0.join("pack.toml");
        fs::write(&pack, "pack_id = \"\"\nversion = \"\"\n").unwrap();
        let result = validate_pack(&dir.0).unwrap();
        for field in ["pack_id", "version"] {
            assert!(result.errors.iter().any(|e| {
                e.contains(&format!("{}: {}", pack.display(), field))
            }));
        }
    }

    #[test]
    fn diagnostics_card_sources_and_parse_causes() {
        let dir = TestDir::new("sources");
        let cards_dir = dir.0.join("cards");
        fs::create_dir_all(&cards_dir).unwrap();
        let first = cards_dir.join("first.toml");
        let second = cards_dir.join("second.toml");
        fs::write(&first, "id = \"same\"\nname = \"First\"\ncard_type = \"x\"\n").unwrap();
        fs::write(&second, "id = \"same\"\nname = \"Second\"\ncard_type = \"x\"\n").unwrap();
        let result = validate_cards_dir(&cards_dir).unwrap();
        assert_eq!(result.errors.len(), 1);
        assert!(result.errors[0].contains(&format!("{}: id", first.display())));
        assert!(result.errors[0].contains(&format!("{}: id", second.display())));

        fs::write(&second, "id = \"\"\nname = \"\"\ncard_type = \"x\"\n").unwrap();
        let result = validate_cards_dir(&cards_dir).unwrap();
        assert!(result.errors.iter().any(|e| e.contains(&format!("{}: id", second.display()))));
        assert!(result.errors.iter().any(|e| e.contains(&format!("{}: name", second.display()))));

        fs::write(&second, "id = 42\nname = \"Bad\"\ncard_type = \"x\"\n").unwrap();
        let result = validate_cards_dir(&cards_dir).unwrap();
        assert!(result.errors[0].contains(&second.display().to_string()));
        assert!(result.errors[0].contains("invalid type"), "{:?}", result.errors);
    }

    #[test]
    fn diagnostics_cards_file_duplicate_and_parse_error() {
        let dir = TestDir::new("cards-file");
        let path = dir.0.join("cards.toml");
        fs::write(
            &path,
            "[[cards]]\nid = \"same\"\nname = \"First\"\ncard_type = \"x\"\n\
             [[cards]]\nid = \"same\"\nname = \"Second\"\ncard_type = \"x\"\n",
        )
        .unwrap();
        let result = validate_cards_file(&path).unwrap();
        assert!(result.errors[0].contains(&format!("{}: cards[0].id", path.display())));
        assert!(result.errors[0].contains(&format!("{}: cards[1].id", path.display())));

        fs::write(&path, "[[cards]]\nid = 42\nname = \"Bad\"\ncard_type = \"x\"\n").unwrap();
        let result = validate_cards_file(&path).unwrap();
        assert!(result.errors[0].contains(&path.display().to_string()));
        assert!(result.errors[0].contains("invalid type"), "{:?}", result.errors);
    }

    #[test]
    fn diagnostics_parse_errors_and_valid_cards_keep_behavior() {
        let dir = TestDir::new("parse");
        let rules = dir.0.join("rules.toml");
        let card = dir.0.join("card.toml");
        let pack = dir.0.join("pack.toml");
        for path in [&rules, &card, &pack] {
            fs::write(path, "invalid = [").unwrap();
        }
        let results = [
            (validate_rules(&rules).unwrap(), &rules),
            (validate_card(&card).unwrap(), &card),
            (validate_pack(&dir.0).unwrap(), &pack),
        ];
        for (result, path) in results {
            assert!(!result.is_valid);
            assert!(result.errors[0].contains(&path.display().to_string()));
            assert!(result.errors[0].contains("TOML parse error"));
        }

        fs::write(&card, "id = \"valid\"\nname = \"Valid\"\ncard_type = \"x\"\n").unwrap();
        let result = validate_card(&card).unwrap();
        assert!(result.is_valid);
        assert!(result.errors.is_empty());
        assert!(result.warnings.is_empty());
    }

    #[test]
    fn test_validate_rules_missing_file() {
        let result = validate_rules("/nonexistent/path/rules.toml").unwrap();
        assert!(!result.is_valid);
        assert!(!result.errors.is_empty());
    }

    #[test]
    fn test_validate_card_missing_file() {
        let result = validate_card("/nonexistent/path/card.toml").unwrap();
        assert!(!result.is_valid);
        assert!(!result.errors.is_empty());
    }

    #[test]
    fn test_validate_script_syntax() {
        // Create a temporary test script with syntax error
        let temp_dir = std::env::temp_dir().join("test_script_validation");
        let _ = fs::remove_dir_all(&temp_dir);
        fs::create_dir_all(&temp_dir).unwrap();

        let bad_script = "let x = ";  // Incomplete statement
        let script_path = temp_dir.join("bad.rhai");
        fs::write(&script_path, bad_script).unwrap();

        let result = validate_script(&script_path).unwrap();
        assert!(!result.is_valid);
        assert!(!result.errors.is_empty());

        // Clean up
        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_validate_empty_script() {
        // Create a temporary empty script
        let temp_dir = std::env::temp_dir().join("test_empty_script");
        let _ = fs::remove_dir_all(&temp_dir);
        fs::create_dir_all(&temp_dir).unwrap();

        let script_path = temp_dir.join("empty.rhai");
        fs::write(&script_path, "").unwrap();

        let result = validate_script(&script_path).unwrap();
        assert!(result.is_valid);  // Empty is valid, just a warning
        assert!(!result.warnings.is_empty());

        // Clean up
        let _ = fs::remove_dir_all(&temp_dir);
    }
}
