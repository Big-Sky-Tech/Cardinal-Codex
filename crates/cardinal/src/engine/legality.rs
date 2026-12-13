use crate::{
    engine::core::GameEngine,
    error::CardinalError,
    ids::{PlayerId, ZoneId},
    model::{
        action::{Action, TargetRef},
        command::{AllowedTargets, ChoiceKind},
    },
    rules::schema::ZoneOwnerScope,
};

pub(super) fn actions(engine: &GameEngine, player: PlayerId) -> Vec<Action> {
    let mut actions = vec![Action::Concede];
    if let Some(choice) = &engine.state.pending_choice {
        let ChoiceKind::ChooseTarget { allowed } = &choice.kind;
        actions.extend(targets(engine, allowed).map(|target| Action::ChooseTarget {
            choice_id: choice.id,
            target,
        }));
    } else {
        actions.push(Action::PassPriority);
        if let Some(play) = engine
            .rules
            .actions
            .iter()
            .find(|action| action.id == "play_card")
        {
            for zone in &engine.state.zones {
                if play.source_zones.as_ref().is_some_and(|sources| {
                    !sources.iter().any(|source| source == zone_base(&zone.id))
                }) {
                    continue;
                }
                actions.extend(zone.cards.iter().map(|&card| Action::PlayCard {
                    card,
                    from: zone.id.clone(),
                }));
            }
        }
    }
    actions.retain(|action| validate(engine, player, action).is_ok());
    actions
}

pub fn validate(
    engine: &GameEngine,
    player: PlayerId,
    action: &Action,
) -> Result<(), CardinalError> {
    if engine.state.ended.is_some() {
        return Err(CardinalError("Game has ended".into()));
    }
    if !engine
        .state
        .players
        .iter()
        .any(|candidate| candidate.id == player)
    {
        return Err(CardinalError(format!("Unknown player {}", player.0)));
    }
    if engine.state.pending_choice.is_some()
        && !matches!(action, Action::ChooseTarget { .. } | Action::Concede)
    {
        return Err(CardinalError(
            "A player must answer the pending choice".into(),
        ));
    }

    match action {
        Action::Concede => Ok(()),
        Action::PassPriority if player == engine.state.turn.priority_player => Ok(()),
        Action::PassPriority => Err(CardinalError(format!(
            "Only priority player {:?} can pass priority",
            engine.state.turn.priority_player,
        ))),
        Action::PlayCard { card, from } => {
            let turn = &engine.state.turn;
            if player != turn.active_player || player != turn.priority_player {
                return Err(CardinalError(
                    "Only the active player with priority can play a card".into(),
                ));
            }
            let phase = engine
                .rules
                .turn
                .phases
                .iter()
                .find(|phase| phase.id == turn.phase.0)
                .ok_or_else(|| CardinalError("Invalid phase".into()))?;
            if !phase.allow_actions
                || phase
                    .steps
                    .iter()
                    .any(|step| step.id == turn.step.0 && !step.allow_actions)
            {
                return Err(CardinalError(format!(
                    "Cannot play cards during {}/{}",
                    phase.id, turn.step.0
                )));
            }
            let play = engine
                .rules
                .actions
                .iter()
                .find(|action| action.id == "play_card")
                .ok_or_else(|| CardinalError("play_card action not defined in rules".into()))?;
            if play.requires_empty_stack && !engine.state.stack.is_empty() {
                return Err(CardinalError(
                    "Cannot play card while the stack is occupied".into(),
                ));
            }
            let zone = engine
                .state
                .zones
                .iter()
                .find(|zone| zone.id == *from)
                .ok_or_else(|| CardinalError("Source zone does not exist".into()))?;
            if zone.owner.is_some_and(|owner| owner != player) {
                return Err(CardinalError(
                    "Cannot play cards from an opponent's zone".into(),
                ));
            }
            if play
                .source_zones
                .as_ref()
                .is_some_and(|sources| !sources.iter().any(|source| source == zone_base(from)))
            {
                return Err(CardinalError(
                    "Source zone does not allow card plays".into(),
                ));
            }
            if !zone.cards.contains(card) {
                return Err(CardinalError(
                    "Card is not in the specified source zone".into(),
                ));
            }
            play_destination(engine, player)?;
            Ok(())
        }
        Action::ChooseTarget { choice_id, target } => {
            let choice = engine
                .state
                .pending_choice
                .as_ref()
                .ok_or_else(|| CardinalError("No pending choice to respond to".into()))?;
            if choice.id != *choice_id || choice.player != player {
                return Err(CardinalError(
                    "This player cannot answer that choice".into(),
                ));
            }
            let ChoiceKind::ChooseTarget { allowed } = &choice.kind;
            if !targets(engine, allowed).any(|candidate| candidate == *target) {
                return Err(CardinalError(
                    "Target is not allowed for this choice".into(),
                ));
            }
            Ok(())
        }
    }
}

fn zone_base(zone: &ZoneId) -> &str {
    zone.0.rsplit_once('@').map_or(zone.0, |(base, _)| base)
}

fn targets(engine: &GameEngine, allowed: &AllowedTargets) -> std::vec::IntoIter<TargetRef> {
    let candidates = match allowed {
        AllowedTargets::AnyPlayer => engine
            .state
            .players
            .iter()
            .map(|player| TargetRef::Player(player.id))
            .collect::<Vec<_>>(),
        AllowedTargets::AnyCreatureOnField => engine
            .state
            .zones
            .iter()
            .filter(|zone| matches!(zone_base(&zone.id), "field" | "battlefield"))
            .flat_map(|zone| zone.cards.iter().copied())
            .filter(|&card| {
                engine
                    .card_definition(card)
                    .is_some_and(|definition| definition.card_type.eq_ignore_ascii_case("creature"))
            })
            .map(TargetRef::Card)
            .collect(),
    };
    candidates.into_iter()
}

pub(super) fn play_destination(
    engine: &GameEngine,
    player: PlayerId,
) -> Result<ZoneId, CardinalError> {
    let name = engine
        .rules
        .actions
        .iter()
        .find(|action| action.id == "play_card")
        .and_then(|action| action.target_zone.as_deref())
        .ok_or_else(|| CardinalError("play_card action has no target zone".into()))?;
    let zone = engine
        .rules
        .zones
        .iter()
        .find(|zone| zone.id == name)
        .ok_or_else(|| CardinalError(format!("Target zone '{name}' is not defined")))?;
    let destination = match zone.owner_scope {
        ZoneOwnerScope::Player => engine.state.player_zone(player, name),
        ZoneOwnerScope::Shared => engine
            .state
            .zones
            .iter()
            .find(|zone| zone.owner.is_none() && zone.id.0 == name),
    };
    destination
        .map(|zone| zone.id.clone())
        .ok_or_else(|| CardinalError(format!("Target zone '{name}' is not in game state")))
}
