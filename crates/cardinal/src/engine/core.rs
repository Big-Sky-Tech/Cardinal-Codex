use crate::{
    engine::scripting::RhaiEngine,
    error::{CardinalError, EngineError, LegalityError},
    ids::{CardId, PlayerId},
    model::action::{Action, TargetRef},
    model::command::{AllowedTargets, ChoiceKind, Command, EffectRef, PendingChoice},
    model::event::Event,
    rules::schema::{CardDef, Ruleset},
    state::gamestate::{CardInstanceData, GameEnd, GameState},
};
use std::collections::HashMap;

pub struct GameEngine {
    pub rules: Ruleset,
    pub state: GameState,
    pub cards: crate::engine::cards::CardRegistry,
    pub scripting: RhaiEngine,
    seed: u64,
    next_choice_id: u32,
    pub(super) next_stack_id: u32,
}

pub struct StepResult {
    pub events: Vec<Event>,
}

impl GameEngine {
    pub fn new(rules: Ruleset, seed: u64, initial_state: GameState) -> Self {
        let cards = crate::engine::cards::build_registry(&rules.cards);
        let scripting = RhaiEngine::new();
        Self { rules, state: initial_state, cards, scripting, seed, next_choice_id: 1, next_stack_id: 1 }
    }

    /// Build a GameEngine directly from a `Ruleset`. This will create a minimal GameState
    /// via `GameState::from_ruleset`.
    pub fn from_ruleset(rules: Ruleset, seed: u64) -> Self {
        let initial = GameState::from_ruleset(&rules);
        Self::new(rules, seed, initial)
    }

    /// Start a fresh match with decks in player order and card IDs from the rules.
    /// Each deck entry becomes a separate card instance, including duplicates.
    pub fn start_game(&mut self, decks: &[&[&str]]) -> Result<StepResult, EngineError> {
        let mut state = GameState::from_ruleset(&self.rules);
        if decks.is_empty() || decks.len() != state.players.len() {
            return Err(CardinalError(format!(
                "Expected {} player decks",
                state.players.len()
            )));
        }
        let definitions: HashMap<_, _> = self
            .cards
            .iter()
            .map(|(&key, definition)| (definition.id.as_str(), key))
            .collect();
        let mut available = (1..=u32::MAX).filter(|id| !self.cards.contains_key(id));
        let player_rules = &self.rules.players;
        for (index, deck) in decks.iter().enumerate() {
            let player = PlayerId(index as u8);
            if !(player_rules.min_deck_size..=player_rules.max_deck_size).contains(&deck.len()) {
                return Err(CardinalError(format!(
                    "Player {index}'s deck has an invalid size: {}",
                    deck.len()
                )));
            }
            let Some(zone_index) = state.player_zone_index(player, "deck") else {
                return Err(CardinalError(format!("Player {index} has no deck zone")));
            };
            if state.player_zone(player, "hand").is_none() {
                return Err(CardinalError(format!("Player {index} has no hand zone")));
            }
            let mut instances = Vec::with_capacity(deck.len());
            for card in *deck {
                let &key = definitions.get(card).ok_or_else(|| {
                    CardinalError(format!("Unknown card ID '{card}' in player {index}'s deck"))
                })?;
                let id = CardId(
                    available
                        .next()
                        .ok_or_else(|| CardinalError("Card ID space exhausted".into()))?,
                );
                let definition = &self.cards[&key];
                state.card_definitions.insert(id, key);
                state.card_instances.insert(
                    id,
                    CardInstanceData {
                        stats: definition.stats.clone(),
                        keywords: definition.keywords.clone(),
                        stat_modifiers: HashMap::new(),
                        counters: HashMap::new(),
                    },
                );
                instances.push(id);
            }
            state.zones[zone_index].cards = instances;
        }
        self.state = super::init::initialize(state, &self.rules, self.seed, false);
        self.next_choice_id = 1;
        self.next_stack_id = 1;
        let mut events = Vec::new();
        self.draw_for_current_step(&mut events);
        Ok(StepResult { events })
    }

    /// Resolve a runtime copy to its authored definition, or look up a legacy card ID.
    pub fn card_definition(&self, card: CardId) -> Option<&CardDef> {
        self.cards.get(&self.state.definition_key(card))
    }

    pub fn legal_actions(&self, player: PlayerId) -> Vec<Action> {
        super::legality::actions(self, player)
    }

    /// Generate the next unique stack item ID
    pub fn next_stack_id(&mut self) -> u32 {
        let id = self.next_stack_id;
        self.next_stack_id += 1;
        id
    }

    /// Generate the next unique choice ID
    pub fn next_choice_id(&mut self) -> u32 {
        let id = self.next_choice_id;
        self.next_choice_id += 1;
        id
    }

    pub fn apply_action(
        &mut self,
        player: PlayerId,
        action: Action,
    ) -> Result<StepResult, EngineError> {
        // 1) validate
        self.validate_action(player, &action)?;

        // 2) apply (reducer)
        let mut events = crate::engine::reducer::apply(self, player, action)?;

        self.check_game_end(&mut events);
        self.auto_resolve_stack(&mut events);
        if self.state.ended.is_none() {
            let before_advance = events.len();
            self.advance_phase_if_ready(&mut events);
            if events.len() != before_advance {
                self.draw_for_current_step(&mut events);
            }
        }
        Ok(StepResult { events })
    }

    fn finish_game(&mut self, winner: Option<PlayerId>, reason: String, events: &mut Vec<Event>) {
        self.state.ended = Some(GameEnd {
            winner,
            reason: reason.clone(),
        });
        events.push(Event::GameEnded { winner, reason });
    }

    fn check_game_end(&mut self, events: &mut Vec<Event>) {
        if self.state.ended.is_none() && self.state.players.iter().any(|player| player.life <= 0) {
            let winner = self
                .state
                .players
                .iter()
                .find(|player| player.life > 0)
                .map(|player| player.id);
            self.finish_game(winner, "Life total reached 0".into(), events);
        }
    }

    fn draw_for_current_step(&mut self, events: &mut Vec<Event>) {
        let has_draw =
            self.rules.actions.iter().any(|action| {
                action.id == "draw_card" && action.speed.as_deref() == Some("system")
            });
        let skip =
            self.state.turn.number == 1 && self.rules.turn.skip_first_turn_draw_for_first_player;
        if self.state.turn.step.0 == "draw" && has_draw && !skip {
            self.apply_commands(
                &[Command::DrawCards {
                    player: self.state.turn.active_player,
                    count: 1,
                }],
                events,
            );
        }
    }

    fn apply_commands(&mut self, commands: &[Command], events: &mut Vec<Event>) -> Option<String> {
        let applied = super::events::commit_with_hand_limit(
            &mut self.state,
            commands,
            self.rules.players.max_hand_size,
        );
        let failure = applied.iter().find_map(|event| match event {
            Event::CommandFailed { reason } => Some(reason.clone()),
            _ => None,
        });
        let exhausted = applied.iter().find_map(|event| match event {
            Event::DrawFromEmptyDeck { player } => Some(*player),
            _ => None,
        });
        events.extend(applied);
        if let Some(player) = exhausted {
            if self
                .rules
                .loss_conditions
                .iter()
                .any(|condition| condition.id == "draw_from_empty_deck")
            {
                let winner = self
                    .state
                    .players
                    .iter()
                    .find(|other| other.id != player && other.life > 0)
                    .map(|other| other.id);
                self.finish_game(
                    winner,
                    format!("Player {} drew from an empty deck", player.0),
                    events,
                );
            }
        }
        self.check_game_end(events);
        failure
    }

    fn auto_resolve_stack(&mut self, events: &mut Vec<Event>) {
        while self.state.ended.is_none() && self.state.pending_choice.is_none() {
            let Some(item) = self.state.stack.last() else {
                break;
            };
            let item_id = item.id;
            if let EffectRef::TargetedDamage { amount } = item.effect {
                if amount < 0 {
                    self.state.stack.pop();
                    events.push(Event::StackFailed {
                        item_id,
                        reason: "Damage amount must be non-negative".into(),
                    });
                    continue;
                }
                let player = item.controller;
                let choice = PendingChoice {
                    id: self.next_choice_id(),
                    player,
                    stack_item_id: Some(item_id),
                    prompt: format!("Choose a player to deal {amount} damage to"),
                    kind: ChoiceKind::ChooseTarget {
                        allowed: AllowedTargets::AnyPlayer,
                    },
                };
                self.apply_commands(&[Command::RequestChoice { player, choice }], events);
                break;
            }

            let result = super::effect_executor::execute_effect(
                &item.effect,
                item.source,
                item.controller,
                &self.state,
                Some(&self.scripting),
            );
            self.state.stack.pop();
            self.settle_stack_item(item_id, result, events);
        }
    }

    fn settle_stack_item(
        &mut self,
        item_id: u32,
        result: Result<Vec<Command>, CardinalError>,
        events: &mut Vec<Event>,
    ) {
        // Publish resolution before the terminal event, so a consumer can process
        // the completed action before handling the end of the match.
        let start = events.len();
        let failure = match result {
            Ok(commands) => self.apply_commands(&commands, events),
            Err(error) => Some(error.0),
        };
        let event = match failure {
            Some(reason) => Event::StackFailed { item_id, reason },
            None => Event::StackResolved { item_id },
        };
        if events[start..]
            .last()
            .is_some_and(|event| matches!(event, Event::GameEnded { .. }))
        {
            events.insert(events.len() - 1, event);
        } else {
            events.push(event);
        }
    }

    pub(super) fn resolve_target(
        &mut self,
        choice_id: u32,
        target: TargetRef,
    ) -> Result<Vec<Event>, CardinalError> {
        let Some(choice) = &self.state.pending_choice else {
            return Err(CardinalError("No pending choice".into()));
        };
        let continuation = match choice.stack_item_id {
            Some(item_id) => match (self.state.stack.last(), &target) {
                (Some(item), TargetRef::Player(player)) if item.id == item_id => {
                    let EffectRef::TargetedDamage { amount } = item.effect else {
                        return Err(CardinalError(
                            "Pending choice has an unsupported stack effect".into(),
                        ));
                    };
                    Some((item_id, *player, amount))
                }
                _ => {
                    return Err(CardinalError(
                        "Pending choice has no matching stack item".into(),
                    ));
                }
            },
            None => None,
        };
        self.state.pending_choice = None;
        let mut events = vec![Event::ChoiceResolved { choice_id, target }];
        if let Some((item_id, player, amount)) = continuation {
            self.state.stack.pop();
            self.settle_stack_item(
                item_id,
                Ok(vec![Command::ChangeLife {
                    player,
                    delta: -amount,
                }]),
                &mut events,
            );
        }
        Ok(events)
    }

    fn advance_phase_if_ready(&mut self, events: &mut Vec<Event>) {
        // Phase advancement logic with priority system:
        // 1. Only advance if stack is empty and no pending choices
        // 2. Check if all players have passed priority
        // 3. If all passed: resolve stack items, reset passes, advance phase
        // 4. If not all passed: don't advance yet, wait for more passes
        
        if !self.state.stack.is_empty() || self.state.pending_choice.is_some() {
            // Can't advance while stack has items or choice is pending
            return;
        }

        let num_players = self.state.players.len() as u32;
        
        // Check if all players have passed priority
        if self.state.turn.priority_passes < num_players {
            // Not all players have passed yet, don't advance
            return;
        }
        
        // All players have passed! Reset priority counter and give priority to active player
        self.state.turn.priority_passes = 0;
        self.state.turn.priority_player = self.state.turn.active_player;

        // Find current phase index
        let current_phase_idx = self.rules.turn.phases.iter()
            .position(|p| p.id.as_str() == self.state.turn.phase.0)
            .unwrap_or(0);
        let current_phase = &self.rules.turn.phases[current_phase_idx];

        // Find current step index within current phase
        let current_step_idx = current_phase.steps.iter()
            .position(|s| s.id.as_str() == self.state.turn.step.0)
            .unwrap_or(0);

        // Try to advance to next step in current phase
        if current_step_idx + 1 < current_phase.steps.len() {
            let next_step = &current_phase.steps[current_step_idx + 1];
            let step_box: Box<str> = next_step.id.clone().into_boxed_str();
            let step_static: &'static str = Box::leak(step_box);
            self.state.turn.step = crate::ids::StepId(step_static);
            events.push(Event::PhaseAdvanced {
                phase: self.state.turn.phase.clone(),
                step: self.state.turn.step.clone(),
            });
            return;
        }

        // No more steps in current phase; advance to next phase
        if current_phase_idx + 1 < self.rules.turn.phases.len() {
            let next_phase = &self.rules.turn.phases[current_phase_idx + 1];
            let phase_box: Box<str> = next_phase.id.clone().into_boxed_str();
            let phase_static: &'static str = Box::leak(phase_box);
            self.state.turn.phase = crate::ids::PhaseId(phase_static);

            // Start at first step of new phase
            if let Some(first_step) = next_phase.steps.first() {
                let step_box: Box<str> = first_step.id.clone().into_boxed_str();
                let step_static: &'static str = Box::leak(step_box);
                self.state.turn.step = crate::ids::StepId(step_static);
            } else {
                self.state.turn.step = crate::ids::StepId("start");
            }

            events.push(Event::PhaseAdvanced {
                phase: self.state.turn.phase.clone(),
                step: self.state.turn.step.clone(),
            });
            return;
        }

        // End of turn: cycle back to first phase and advance turn number
        if let Some(first_phase) = self.rules.turn.phases.first() {
            let phase_box: Box<str> = first_phase.id.clone().into_boxed_str();
            let phase_static: &'static str = Box::leak(phase_box);
            self.state.turn.phase = crate::ids::PhaseId(phase_static);

            if let Some(first_step) = first_phase.steps.first() {
                let step_box: Box<str> = first_step.id.clone().into_boxed_str();
                let step_static: &'static str = Box::leak(step_box);
                self.state.turn.step = crate::ids::StepId(step_static);
            } else {
                self.state.turn.step = crate::ids::StepId("start");
            }

            self.state.turn.number += 1;

            // Rotate active player and give them priority
            let next_player_idx = (self.state.turn.active_player.0 + 1) % num_players as u8;
            self.state.turn.active_player = crate::ids::PlayerId(next_player_idx);
            self.state.turn.priority_player = self.state.turn.active_player;

            events.push(Event::PhaseAdvanced {
                phase: self.state.turn.phase.clone(),
                step: self.state.turn.step.clone(),
            });
        }
    }

    fn validate_action(&self, player: PlayerId, action: &Action) -> Result<(), LegalityError> {
        crate::engine::legality::validate(self, player, action)
    }
}
