use crate::state::gamestate::{GameState, CardInstanceData};
use crate::model::command::Command;
use crate::model::event::Event;
use crate::ids::CardId;
use crate::error::EngineError;
use crate::util::rng::GameRng;
use std::collections::HashMap;

/// Atomically apply commands, using the supplied RNG for shuffles.
///
/// Card movements and targets, player references, and shuffle zones are checked. On error
/// neither the state nor the RNG advances. Reuse the same RNG across calls to
/// preserve a deterministic sequence of shuffles.
pub fn try_commit_commands_with_rng(
    state: &mut GameState,
    rng: &mut GameRng,
    commands: &[Command],
) -> Result<Vec<Event>, EngineError> {
    let mut next_state = state.clone();
    let mut next_rng = rng.clone();
    let mut events = Vec::new();
    for command in commands {
        match command {
            Command::MoveCard { card, from, to } => {
                let source = next_state.zones.iter().find(|zone| zone.id == *from)
                    .ok_or_else(|| crate::error::CardinalError(format!("Source zone '{}' does not exist", from.0)))?;
                if !source.cards.contains(card) {
                    return Err(crate::error::CardinalError(format!("Card {} is not in source zone '{}'", card.0, from.0)));
                }
                if !next_state.zones.iter().any(|zone| zone.id == *to) {
                    return Err(crate::error::CardinalError(format!("Destination zone '{}' does not exist", to.0)));
                }
            }
            Command::ShuffleZone { zone } => {
                let target = next_state.zones.iter_mut().find(|candidate| candidate.id == *zone)
                    .ok_or_else(|| crate::error::CardinalError(format!("Zone '{}' does not exist", zone.0)))?;
                next_rng.shuffle(&mut target.cards);
                events.push(Event::ZoneShuffled { zone: zone.clone() });
                continue;
            }
            Command::ChangeLife { player, .. }
            | Command::SetLife { player, .. }
            | Command::GainResource { player, .. }
            | Command::SpendResource { player, .. }
            | Command::SetResource { player, .. }
            | Command::RequestChoice { player, .. } => {
                if !next_state.players.iter().any(|candidate| candidate.id == *player) {
                    return Err(crate::error::CardinalError(format!("Player {} does not exist", player.0)));
                }
            }
            Command::CreateToken { .. } => {
                return Err(crate::error::CardinalError(
                    "CreateToken is unsupported: token type is not represented in game state".to_string(),
                ));
            }
            Command::ModifyStats { card, .. }
            | Command::SetStats { card, .. }
            | Command::ModifyStat { card, .. }
            | Command::SetStat { card, .. }
            | Command::GrantKeyword { card, .. }
            | Command::RemoveKeyword { card, .. }
            | Command::AddCounter { card, .. }
            | Command::RemoveCounter { card, .. } => {
                if !next_state.zones.iter().any(|zone| zone.cards.contains(card)) {
                    return Err(crate::error::CardinalError(format!(
                        "Card {} is not in any zone", card.0
                    )));
                }
            }
            Command::PushStack { item } => {
                if !next_state.players.iter().any(|candidate| candidate.id == item.controller) {
                    return Err(crate::error::CardinalError(format!(
                        "Player {} does not exist", item.controller.0
                    )));
                }
            }
        }
        events.extend(commit_commands(&mut next_state, std::slice::from_ref(command))?);
    }
    *state = next_state;
    *rng = next_rng;
    Ok(events)
}

/// Apply a batch of commands without RNG-dependent commands.
///
/// Shuffle commands are rejected before any commands are applied. Use
/// [`try_commit_commands_with_rng`] to apply shuffles.
pub fn commit_commands(state: &mut GameState, commands: &[Command]) -> Result<Vec<Event>, EngineError> {
    if let Some(Command::ShuffleZone { zone }) =
        commands.iter().find(|command| matches!(command, Command::ShuffleZone { .. }))
    {
        return Err(crate::error::CardinalError(format!(
            "Cannot shuffle zone '{}' without an RNG; use try_commit_commands_with_rng",
            zone.0
        )));
    }
    let mut events = Vec::new();

    for cmd in commands {
        match cmd {
            Command::MoveCard { card, from, to } => {
                // Remove card from source zone
                if let Some(zone) = state.zones.iter_mut().find(|z| z.id == *from) {
                    if let Some(index) = zone.cards.iter().position(|c| c == card) {
                        zone.cards.remove(index);
                    }
                }
                // Add card to destination zone
                if let Some(zone) = state.zones.iter_mut().find(|z| z.id == *to) {
                    zone.cards.push(*card);
                }
                events.push(Event::CardMoved { card: *card, from: from.clone(), to: to.clone() });
            }
            Command::ChangeLife { player, delta } => {
                if let Some(p) = state.players.iter_mut().find(|pl| pl.id == *player) {
                    p.life += delta;
                }
                events.push(Event::LifeChanged { player: *player, delta: *delta });
            }
            Command::SetLife { player, amount } => {
                if let Some(p) = state.players.iter_mut().find(|pl| pl.id == *player) {
                    p.life = *amount;
                }
                events.push(Event::LifeSet { player: *player, amount: *amount });
            }
            Command::PushStack { item } => {
                let stack_id = item.id;
                state.stack.push(item.clone());
                events.push(Event::StackPushed { item_id: stack_id });
            }
            Command::RequestChoice { player, choice } => {
                state.pending_choice = Some(choice.clone());
                events.push(Event::ChoiceRequested { choice_id: choice.id, player: *player });
            }
            Command::ShuffleZone { zone } => return Err(crate::error::CardinalError(format!(
                "Cannot shuffle zone '{}' without an RNG; use try_commit_commands_with_rng",
                zone.0
            ))),
            Command::ModifyStats { card, power, toughness } => {
                let instance = state.card_instances.entry(*card).or_insert_with(|| CardInstanceData {
                    stats: HashMap::new(),
                    stat_modifiers: HashMap::new(),
                    keywords: Vec::new(),
                    counters: HashMap::new(),
                });
                *instance.stat_modifiers.entry("power".to_string()).or_insert(0) += *power;
                *instance.stat_modifiers.entry("toughness".to_string()).or_insert(0) += *toughness;
                events.push(Event::StatsModified { card: *card, power: *power, toughness: *toughness });
            }
            Command::SetStats { card, power, toughness } => {
                let instance = state.card_instances.entry(*card).or_insert_with(|| CardInstanceData {
                    stats: HashMap::new(),
                    stat_modifiers: HashMap::new(),
                    keywords: Vec::new(),
                    counters: HashMap::new(),
                });
                instance.stats.insert("power".to_string(), power.to_string());
                instance.stats.insert("toughness".to_string(), toughness.to_string());
                events.push(Event::StatsSet { card: *card, power: *power, toughness: *toughness });
            }
            Command::ModifyStat { card, stat_name, delta } => {
                let instance = state.card_instances.entry(*card).or_insert_with(|| CardInstanceData {
                    stats: HashMap::new(),
                    stat_modifiers: HashMap::new(),
                    keywords: Vec::new(),
                    counters: HashMap::new(),
                });
                *instance.stat_modifiers.entry(stat_name.clone()).or_insert(0) += *delta;
                events.push(Event::StatModified { card: *card, stat_name: stat_name.clone(), delta: *delta });
            }
            Command::SetStat { card, stat_name, value } => {
                let instance = state.card_instances.entry(*card).or_insert_with(|| CardInstanceData {
                    stats: HashMap::new(),
                    stat_modifiers: HashMap::new(),
                    keywords: Vec::new(),
                    counters: HashMap::new(),
                });
                instance.stats.insert(stat_name.clone(), value.clone());
                events.push(Event::StatSet { card: *card, stat_name: stat_name.clone(), value: value.clone() });
            }
            Command::GrantKeyword { card, keyword } => {
                let instance = state.card_instances.entry(*card).or_insert_with(|| CardInstanceData {
                    stats: HashMap::new(),
                    stat_modifiers: HashMap::new(),
                    keywords: Vec::new(),
                    counters: HashMap::new(),
                });
                if !instance.keywords.contains(keyword) {
                    instance.keywords.push(keyword.clone());
                }
                events.push(Event::KeywordGranted { card: *card, keyword: keyword.clone() });
            }
            Command::RemoveKeyword { card, keyword } => {
                if let Some(instance) = state.card_instances.get_mut(card) {
                    instance.keywords.retain(|k| k != keyword);
                }
                events.push(Event::KeywordRemoved { card: *card, keyword: keyword.clone() });
            }
            Command::GainResource { player, resource, amount } => {
                if let Some(p) = state.players.iter_mut().find(|pl| pl.id == *player) {
                    *p.resources.entry(resource.clone()).or_insert(0) += *amount;
                }
                events.push(Event::ResourceGained { player: *player, resource: resource.clone(), amount: *amount });
            }
            Command::SpendResource { player, resource, amount } => {
                if let Some(p) = state.players.iter_mut().find(|pl| pl.id == *player) {
                    *p.resources.entry(resource.clone()).or_insert(0) -= *amount;
                }
                events.push(Event::ResourceSpent { player: *player, resource: resource.clone(), amount: *amount });
            }
            Command::SetResource { player, resource, amount } => {
                if let Some(p) = state.players.iter_mut().find(|pl| pl.id == *player) {
                    p.resources.insert(resource.clone(), *amount);
                }
                events.push(Event::ResourceSet { player: *player, resource: resource.clone(), amount: *amount });
            }
            Command::CreateToken { player, token_type, zone } => {
                // Generate a new card ID for the token
                // Use a simple approach: find max CardId and add 1
                let max_id = state.zones.iter()
                    .flat_map(|z| &z.cards)
                    .map(|c| c.0)
                    .max()
                    .unwrap_or(0);
                let token_id = CardId(max_id + 1);
                
                // Add token to the specified zone
                if let Some(z) = state.zones.iter_mut().find(|z| z.id == *zone) {
                    z.cards.push(token_id);
                }
                
                // Initialize token instance data
                let instance = CardInstanceData {
                    stats: HashMap::new(),
                    stat_modifiers: HashMap::new(),
                    keywords: Vec::new(),
                    counters: HashMap::new(),
                };
                state.card_instances.insert(token_id, instance);
                
                events.push(Event::TokenCreated { 
                    player: *player, 
                    token_type: token_type.clone(), 
                    card: token_id,
                    zone: zone.clone(),
                });
            }
            Command::AddCounter { card, counter_type, amount } => {
                let instance = state.card_instances.entry(*card).or_insert_with(|| CardInstanceData {
                    stats: HashMap::new(),
                    stat_modifiers: HashMap::new(),
                    keywords: Vec::new(),
                    counters: HashMap::new(),
                });
                *instance.counters.entry(counter_type.clone()).or_insert(0) += *amount;
                events.push(Event::CounterAdded { card: *card, counter_type: counter_type.clone(), amount: *amount });
            }
            Command::RemoveCounter { card, counter_type, amount } => {
                if let Some(instance) = state.card_instances.get_mut(card) {
                    let current = instance.counters.entry(counter_type.clone()).or_insert(0);
                    *current = (*current - *amount).max(0);
                }
                events.push(Event::CounterRemoved { card: *card, counter_type: counter_type.clone(), amount: *amount });
            }
        }
    }

    Ok(events)
}

// Event handling logic
