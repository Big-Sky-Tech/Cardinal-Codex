use crate::{
    engine::core::GameEngine,
    ids::PlayerId,
    model::action::Action,
    model::event::Event,
    model::command::Command,
    error::CardinalError,
};

/// Apply an action to the game state, returning events that occurred.
/// This includes: direct action effects, trigger evaluation, and command application.
pub fn apply(engine: &mut GameEngine, player: PlayerId, action: Action) -> Result<Vec<Event>, CardinalError> {
    match action {
        Action::PassPriority => {
            // Only the priority player can pass priority
            if player != engine.state.turn.priority_player {
                return Err(CardinalError("Only the priority player can pass priority".to_string()));
            }
            
            // Track this player's pass
            engine.state.turn.priority_passes += 1;
            
            // Check if all players have passed (priority_passes == num_players means full round)
            let num_players = engine.state.players.len() as u32;
            let all_passed = engine.state.turn.priority_passes >= num_players;
            
            // Rotate priority to next player if not all have passed
            if !all_passed {
                let next_priority_idx = (player.0 + 1) % num_players as u8;
                engine.state.turn.priority_player = crate::ids::PlayerId(next_priority_idx);
            }
            
            Ok(vec![Event::PriorityPassed { by: player }])
        }
        Action::Concede => {
            // Handle concede - determine winner as the other player (or None if no valid winner)
            let winner = engine.state.players.iter()
                .find(|p| p.id != player)
                .map(|p| p.id);
            
            // Mark game as ended
            engine.state.ended = Some(crate::state::gamestate::GameEnd {
                winner,
                reason: format!("Player {:?} conceded", player),
            });
            
            Ok(vec![Event::GameEnded { 
                winner, 
                reason: format!("Player {:?} conceded", player),
            }])
        }
        Action::PlayCard { card, from } => {
            let target_zone = super::legality::play_destination(engine, player)?;
            engine.state.turn.priority_passes = 0;

            // Generate commands to move the card
            let commands = vec![
                Command::MoveCard { card, from, to: target_zone },
            ];
            
            // Commit commands to state and collect events
            let mut events = crate::engine::events::commit_commands(&mut engine.state, &commands);
            
            // Add the CardPlayed event
            let card_played_event = Event::CardPlayed { player, card };
            events.push(card_played_event.clone());
            
            // Evaluate triggers from CardPlayed event
            let trigger_commands = crate::engine::triggers::evaluate_triggers(engine, &card_played_event);
            let trigger_events = crate::engine::events::commit_commands(&mut engine.state, &trigger_commands);
            events.extend(trigger_events);
            
            // Evaluate triggers from CardMoved events (extract them first to avoid borrow issues)
            let card_moved_events: Vec<Event> = events.iter()
                .filter(|e| matches!(e, Event::CardMoved { .. }))
                .cloned()
                .collect();
            
            for event in card_moved_events {
                let trigger_commands = crate::engine::triggers::evaluate_triggers(engine, &event);
                let trigger_events = crate::engine::events::commit_commands(&mut engine.state, &trigger_commands);
                events.extend(trigger_events);
            }
            
            Ok(events)
        }
        Action::ChooseTarget { choice_id, target } => engine.resolve_target(choice_id, target),
    }
}
