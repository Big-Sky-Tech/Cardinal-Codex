use crate::{
    ids::CardId,
    model::command::{Command, EffectRef, StackItem},
    rules::schema::{CardDef, Ruleset},
};
use std::collections::{HashMap, HashSet};

/// Maps card IDs to their definitions for O(1) lookup during gameplay
pub type CardRegistry = HashMap<u32, CardDef>;

/// Build a card registry from card definitions without validation
pub fn build_registry(cards: &[CardDef]) -> CardRegistry {
    let mut registry = HashMap::new();
    let mut authored = Vec::new();
    for card in cards {
        if let Ok(id) = card.id.parse::<u32>() {
            registry.insert(id, card.clone());
        } else {
            authored.push(card);
        }
    }

    // Loaders can discover files in different orders. Reserve numeric IDs first
    // and assign the remaining IDs in authored ID order.
    authored.sort_by(|left, right| left.id.cmp(&right.id));
    let mut available = 1..=u32::MAX;
    for card in authored {
        if let Some(id) = available.find(|id| !registry.contains_key(id)) {
            registry.insert(id, card.clone());
        }
    }
    registry
}

/// Build a card registry from card definitions with ruleset validation
/// This validates that cards only reference keywords defined in the ruleset
pub fn build_validated_registry(
    cards: &[CardDef],
    ruleset: &Ruleset,
) -> Result<CardRegistry, String> {
    // Build set of valid keyword IDs from ruleset
    let valid_keywords: HashSet<String> = ruleset.keywords.iter().map(|k| k.id.clone()).collect();

    for card_def in cards {
        // Validate keywords - each keyword must exist in ruleset
        for keyword in &card_def.keywords {
            if !valid_keywords.contains(keyword) {
                let mut sorted_keywords: Vec<_> = valid_keywords.iter().collect();
                sorted_keywords.sort();
                let keyword_list = if sorted_keywords.len() > 10 {
                    format!(
                        "{:?} and {} more",
                        &sorted_keywords[..10],
                        sorted_keywords.len() - 10
                    )
                } else {
                    format!(
                        "{}",
                        sorted_keywords
                            .iter()
                            .map(|s| s.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                };

                return Err(format!(
                    "Card '{}' (ID: {}) references undefined keyword '{}'. Valid keywords: {}",
                    card_def.name, card_def.id, keyword, keyword_list
                ));
            }
        }
    }

    Ok(build_registry(cards))
}

/// Get a card definition by ID
pub fn get_card(registry: &CardRegistry, card_id: CardId) -> Option<&CardDef> {
    registry.get(&card_id.0)
}

/// Generate commands from a card's abilities when an event matches a trigger
pub fn generate_ability_commands(
    card_id: CardId,
    event_trigger: &str,
    controller: crate::ids::PlayerId,
    registry: &CardRegistry,
    next_stack_id: &mut u32,
) -> Vec<Command> {
    get_card(registry, card_id)
        .map(|definition| {
            commands_for_definition(
                card_id,
                event_trigger,
                controller,
                definition,
                next_stack_id,
            )
        })
        .unwrap_or_default()
}

pub(super) fn commands_for_definition(
    card_id: CardId,
    event_trigger: &str,
    controller: crate::ids::PlayerId,
    definition: &CardDef,
    next_stack_id: &mut u32,
) -> Vec<Command> {
    definition
        .abilities
        .iter()
        .filter(|ability| ability.trigger == event_trigger)
        .map(|ability| {
            effect_to_command(
                card_id,
                &ability.effect,
                &ability.params,
                controller,
                next_stack_id,
            )
        })
        .collect()
}

/// Convert a card ability effect into an engine Command
fn effect_to_command(
    source: CardId,
    effect_kind: &str,
    params: &std::collections::HashMap<String, String>,
    controller: crate::ids::PlayerId,
    stack_id: &mut u32,
) -> Command {
    let id = *stack_id;
    *stack_id += 1;
    Command::PushStack {
        item: StackItem {
            id,
            source: Some(source),
            controller,
            effect: configured_effect(source, effect_kind, params, controller),
        },
    }
}

fn configured_effect(
    source: CardId,
    effect_kind: &str,
    params: &HashMap<String, String>,
    controller: crate::ids::PlayerId,
) -> EffectRef {
    if let Some(script_name) = effect_kind.strip_prefix("script:") {
        return EffectRef::Scripted(script_name.to_owned());
    }

    let effect = match effect_kind {
        "damage" => {
            let amount = params
                .get("amount")
                .and_then(|s| s.parse::<i32>().ok())
                .unwrap_or(1);

            if params
                .get("target")
                .is_some_and(|target| target == "any_player")
            {
                return EffectRef::TargetedDamage { amount };
            }
            format!("damage_{}", amount)
        }
        "draw" => {
            let amount = params
                .get("amount")
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(1);

            format!("draw_{}", amount)
        }
        "gain_life" => {
            let amount = params
                .get("amount")
                .and_then(|s| s.parse::<i32>().ok())
                .unwrap_or(1);

            format!("gain_life_{}", amount)
        }
        "pump" => {
            let power = params
                .get("power")
                .and_then(|s| s.parse::<i32>().ok())
                .unwrap_or(1);
            let toughness = params
                .get("toughness")
                .and_then(|s| s.parse::<i32>().ok())
                .unwrap_or(1);

            format!("pump_{}_{}", power, toughness)
        }
        "lose_life" => {
            let amount = params
                .get("amount")
                .and_then(|s| s.parse::<i32>().ok())
                .unwrap_or(1);
            let player = params
                .get("player")
                .and_then(|s| s.parse::<u8>().ok())
                .unwrap_or(controller.0);

            format!("lose_life_{}_player_{}", amount, player)
        }
        "set_life" => {
            let amount = params
                .get("amount")
                .and_then(|s| s.parse::<i32>().ok())
                .unwrap_or(20);
            let player = params
                .get("player")
                .and_then(|s| s.parse::<u8>().ok())
                .unwrap_or(controller.0);

            format!("set_life_{}_player_{}", amount, player)
        }
        "set_stats" => {
            let power = params
                .get("power")
                .and_then(|s| s.parse::<i32>().ok())
                .unwrap_or(0);
            let toughness = params
                .get("toughness")
                .and_then(|s| s.parse::<i32>().ok())
                .unwrap_or(0);
            let card = params
                .get("card")
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(source.0);

            format!("set_stats_{}_{}_{}", card, power, toughness)
        }
        "grant_keyword" => {
            let keyword = params.get("keyword").map(|s| s.as_str()).unwrap_or("");
            let card = params
                .get("card")
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(source.0);

            format!("grant_keyword_{}_{}", card, keyword)
        }
        "remove_keyword" => {
            let keyword = params.get("keyword").map(|s| s.as_str()).unwrap_or("");
            let card = params
                .get("card")
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(source.0);

            format!("remove_keyword_{}_{}", card, keyword)
        }
        "gain_resource" => {
            let resource = params.get("resource").map(|s| s.as_str()).unwrap_or("mana");
            let amount = params
                .get("amount")
                .and_then(|s| s.parse::<i32>().ok())
                .unwrap_or(1);
            let player = params
                .get("player")
                .and_then(|s| s.parse::<u8>().ok())
                .unwrap_or(controller.0);

            format!("gain_resource_{}_{}_{}", player, resource, amount)
        }
        "spend_resource" => {
            let resource = params.get("resource").map(|s| s.as_str()).unwrap_or("mana");
            let amount = params
                .get("amount")
                .and_then(|s| s.parse::<i32>().ok())
                .unwrap_or(1);
            let player = params
                .get("player")
                .and_then(|s| s.parse::<u8>().ok())
                .unwrap_or(controller.0);

            format!("spend_resource_{}_{}_{}", player, resource, amount)
        }
        "set_resource" => {
            let resource = params.get("resource").map(|s| s.as_str()).unwrap_or("mana");
            let amount = params
                .get("amount")
                .and_then(|s| s.parse::<i32>().ok())
                .unwrap_or(0);
            let player = params
                .get("player")
                .and_then(|s| s.parse::<u8>().ok())
                .unwrap_or(controller.0);

            format!("set_resource_{}_{}_{}", player, resource, amount)
        }
        "add_counter" => {
            let counter_type = params
                .get("counter_type")
                .map(|s| s.as_str())
                .unwrap_or("+1/+1");
            let amount = params
                .get("amount")
                .and_then(|s| s.parse::<i32>().ok())
                .unwrap_or(1);
            let card = params
                .get("card")
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(source.0);

            format!("add_counter_{}_{}_{}", card, counter_type, amount)
        }
        "remove_counter" => {
            let counter_type = params
                .get("counter_type")
                .map(|s| s.as_str())
                .unwrap_or("+1/+1");
            let amount = params
                .get("amount")
                .and_then(|s| s.parse::<i32>().ok())
                .unwrap_or(1);
            let card = params
                .get("card")
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(source.0);

            format!("remove_counter_{}_{}_{}", card, counter_type, amount)
        }
        "create_token" => {
            let token_type = params
                .get("token_type")
                .map(|s| s.as_str())
                .unwrap_or("1/1_soldier");
            let zone = params.get("zone").map(|s| s.as_str()).unwrap_or("field");
            let player = params
                .get("player")
                .and_then(|s| s.parse::<u8>().ok())
                .unwrap_or(controller.0);

            format!("create_token_{}_{}_{}", player, token_type, zone)
        }
        "move_card" => {
            let card = params
                .get("card")
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(source.0);
            let from_zone = params
                .get("from_zone")
                .map(|s| s.as_str())
                .unwrap_or("hand");
            let to_zone = params.get("to_zone").map(|s| s.as_str()).unwrap_or("field");

            format!("move_card_{}_{}_{}", card, from_zone, to_zone)
        }
        _ => effect_kind.to_owned(),
    };
    EffectRef::ConfiguredBuiltin(effect)
}

/// Check if a card has a specific keyword
pub fn card_has_keyword(card_def: &CardDef, keyword_id: &str) -> bool {
    card_def.keywords.iter().any(|k| k == keyword_id)
}

/// Get a card's stat value by key
pub fn get_card_stat<'a>(card_def: &'a CardDef, stat_key: &str) -> Option<&'a String> {
    card_def.stats.get(stat_key)
}

/// Get a card's stat as an integer
pub fn get_card_stat_i32(card_def: &CardDef, stat_key: &str) -> Option<i32> {
    card_def.stats.get(stat_key)
        .and_then(|s| s.parse::<i32>().ok())
}

/// Get a card's stat as an integer, returning Result for better error handling
pub fn parse_card_stat_i32(card_def: &CardDef, stat_key: &str) -> Result<i32, String> {
    match card_def.stats.get(stat_key) {
        None => Err(format!("Stat '{}' not found on card '{}'", stat_key, card_def.name)),
        Some(value) => value.parse::<i32>()
            .map_err(|_| format!("Stat '{}' on card '{}' has invalid integer value: '{}'", stat_key, card_def.name, value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::schema::{Keyword, Ruleset, GameInfo, PlayerRules, TurnStructure};
    
    fn minimal_ruleset() -> Ruleset {
        Ruleset {
            game: GameInfo {
                id: "test".to_string(),
                name: "Test Game".to_string(),
                version: "1.0".to_string(),
                description: "Test".to_string(),
            },
            players: PlayerRules {
                min_players: 2,
                max_players: 2,
                starting_life: 20,
                max_life: 100,
                starting_hand_size: 5,
                max_hand_size: 10,
                min_deck_size: 40,
                max_deck_size: 60,
                mulligan_rule: "none".to_string(),
                first_player_rule: "random".to_string(),
            },
            zones: vec![],
            resources: vec![],
            turn: TurnStructure {
                priority_system: true,
                skip_first_turn_draw_for_first_player: false,
                phases: vec![],
            },
            actions: vec![],
            stack: crate::rules::schema::StackRules {
                enabled: true,
                resolve_order: "lifo".to_string(),
                auto_resolve_on_pass: true,
            },
            trigger_kinds: vec![],
            keywords: vec![
                Keyword {
                    id: "flying".to_string(),
                    name: "Flying".to_string(),
                    description: "Can only be blocked by flying creatures".to_string(),
                },
                Keyword {
                    id: "quick".to_string(),
                    name: "Quick".to_string(),
                    description: "Can be played at instant speed".to_string(),
                },
            ],
            win_conditions: vec![],
            loss_conditions: vec![],
            cards: vec![],
        }
    }
    
    #[test]
    fn test_validate_valid_keywords() {
        let ruleset = minimal_ruleset();
        let mut card = CardDef {
            id: "1".to_string(),
            name: "Test Card".to_string(),
            card_type: "creature".to_string(),
            cost: None,
            description: None,
            abilities: vec![],
            script_path: None,
            keywords: vec!["flying".to_string()],
            stats: std::collections::HashMap::new(),
        };
        
        let result = build_validated_registry(&[card.clone()], &ruleset);
        assert!(result.is_ok());
        
        // Test with multiple valid keywords
        card.keywords = vec!["flying".to_string(), "quick".to_string()];
        let result = build_validated_registry(&[card], &ruleset);
        assert!(result.is_ok());
    }
    
    #[test]
    fn test_validate_invalid_keyword() {
        let ruleset = minimal_ruleset();
        let card = CardDef {
            id: "1".to_string(),
            name: "Test Card".to_string(),
            card_type: "creature".to_string(),
            cost: None,
            description: None,
            abilities: vec![],
            script_path: None,
            keywords: vec!["invalid_keyword".to_string()],
            stats: std::collections::HashMap::new(),
        };
        
        let result = build_validated_registry(&[card], &ruleset);
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("undefined keyword"));
    }
    
    #[test]
    fn test_card_has_keyword() {
        let card = CardDef {
            id: "1".to_string(),
            name: "Test Card".to_string(),
            card_type: "creature".to_string(),
            cost: None,
            description: None,
            abilities: vec![],
            script_path: None,
            keywords: vec!["flying".to_string(), "quick".to_string()],
            stats: std::collections::HashMap::new(),
        };
        
        assert!(card_has_keyword(&card, "flying"));
        assert!(card_has_keyword(&card, "quick"));
        assert!(!card_has_keyword(&card, "haste"));
    }
    
    #[test]
    fn test_get_card_stats() {
        let mut stats = std::collections::HashMap::new();
        stats.insert("power".to_string(), "3".to_string());
        stats.insert("toughness".to_string(), "4".to_string());
        
        let card = CardDef {
            id: "1".to_string(),
            name: "Test Creature".to_string(),
            card_type: "creature".to_string(),
            cost: None,
            description: None,
            abilities: vec![],
            script_path: None,
            keywords: vec![],
            stats,
        };
        
        assert_eq!(get_card_stat(&card, "power"), Some(&"3".to_string()));
        assert_eq!(get_card_stat_i32(&card, "power"), Some(3));
        assert_eq!(get_card_stat_i32(&card, "toughness"), Some(4));
        assert_eq!(get_card_stat(&card, "missing"), None);
    }
    
    #[test]
    fn test_parse_card_stat_i32() {
        let mut stats = std::collections::HashMap::new();
        stats.insert("power".to_string(), "3".to_string());
        stats.insert("invalid".to_string(), "not_a_number".to_string());
        
        let card = CardDef {
            id: "1".to_string(),
            name: "Test Creature".to_string(),
            card_type: "creature".to_string(),
            cost: None,
            description: None,
            abilities: vec![],
            script_path: None,
            keywords: vec![],
            stats,
        };
        
        // Valid stat
        assert_eq!(parse_card_stat_i32(&card, "power"), Ok(3));
        
        // Missing stat
        assert!(parse_card_stat_i32(&card, "missing").is_err());
        assert!(parse_card_stat_i32(&card, "missing").unwrap_err().contains("not found"));
        
        // Invalid integer
        assert!(parse_card_stat_i32(&card, "invalid").is_err());
        assert!(parse_card_stat_i32(&card, "invalid").unwrap_err().contains("invalid integer value"));
    }
}
