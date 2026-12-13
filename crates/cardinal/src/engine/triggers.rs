use crate::{
    engine::core::GameEngine,
    model::{command::Command, event::Event},
};

/// Evaluate which card abilities fire in response to an event.
pub fn evaluate_triggers(engine: &mut GameEngine, event: &Event) -> Vec<Command> {
    let (card, controller, trigger) = match event {
        Event::CardMoved { card, to, .. } if to.0.starts_with("field") => {
            let owner = engine
                .state
                .zones
                .iter()
                .find(|zone| zone.id == *to)
                .and_then(|zone| zone.owner);
            let Some(controller) = owner else {
                return Vec::new();
            };
            (*card, controller, "etb")
        }
        Event::CardPlayed { player, card } => (*card, *player, "on_play"),
        _ => return Vec::new(),
    };
    let Some(definition) = engine.card_definition(card) else {
        return Vec::new();
    };
    let mut next_stack_id = engine.next_stack_id;
    let commands = super::cards::commands_for_definition(
        card,
        trigger,
        controller,
        definition,
        &mut next_stack_id,
    );
    engine.next_stack_id = next_stack_id;
    commands
}
