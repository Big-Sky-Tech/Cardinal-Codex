use cardinal::ids::{CardId, PlayerId};
use cardinal::model::action::TargetRef;
use cardinal::{Action, EngineError, Event, GameEngine, load_game_config};
use std::io::{self, Write};
use std::path::Path;
use std::process::ExitCode;

const DEFAULT_SEED: u64 = 42;
const DECK: &[&str] = &[
    "fireball",
    "fireball",
    "fireball",
    "fireball",
    "fireball",
    "fireball",
    "fireball",
    "fireball",
    "goblin_warrior",
    "healing_potion",
];

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let mut seed = DEFAULT_SEED;
    let mut interactive = false;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--play" => interactive = true,
            "--seed" => {
                seed = args
                    .next()
                    .and_then(|seed| seed.parse().ok())
                    .ok_or("--seed requires an unsigned integer")?;
            }
            "--help" | "-h" => {
                println!("Usage: test-game [--play] [--seed NUMBER]");
                return Ok(());
            }
            _ => return Err(format!("Unknown option '{arg}'. Use --help for usage.")),
        }
    }

    let (mut engine, opening_events) = start_match(seed).map_err(|error| error.0)?;
    println!("{} (seed {seed})", engine.rules.game.name);
    print_events(&engine, &opening_events)?;
    while engine.state.ended.is_none() {
        let (player, actions) = next_actions(&engine);
        let action = if interactive {
            let Some(action) = prompt(&engine, player, &actions)? else {
                return Ok(());
            };
            action
        } else {
            demo_action(player, &actions).ok_or("No playable action")?
        };
        let step = engine
            .apply_action(player, action)
            .map_err(|error| error.0)?;
        print_events(&engine, &step.events)?;
    }
    Ok(())
}

fn start_match(seed: u64) -> Result<(GameEngine, Vec<Event>), EngineError> {
    start_with_decks(seed, &[DECK, DECK])
}

fn start_with_decks(seed: u64, decks: &[&[&str]]) -> Result<(GameEngine, Vec<Event>), EngineError> {
    let rules_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("rules.toml");
    let rules = load_game_config(rules_path, None)?;
    let mut engine = GameEngine::from_ruleset(rules, seed);
    let opening = engine.start_game(decks)?;
    Ok((engine, opening.events))
}

fn next_actions(engine: &GameEngine) -> (PlayerId, Vec<Action>) {
    let player = engine
        .state
        .pending_choice
        .as_ref()
        .map_or(engine.state.turn.priority_player, |choice| choice.player);
    (player, engine.legal_actions(player))
}

fn demo_action(player: PlayerId, actions: &[Action]) -> Option<Action> {
    actions
        .iter()
        .find(|action| match action {
            Action::ChooseTarget {
                target: TargetRef::Player(target),
                ..
            } => *target != player,
            Action::PlayCard { .. } => true,
            _ => false,
        })
        .or_else(|| {
            actions
                .iter()
                .find(|action| **action == Action::PassPriority)
        })
        .cloned()
}

fn prompt(
    engine: &GameEngine,
    player: PlayerId,
    actions: &[Action],
) -> Result<Option<Action>, String> {
    let turn = &engine.state.turn;
    println!(
        "\nTurn {} · {}/{} · Player {}",
        turn.number, turn.phase.0, turn.step.0, player.0
    );
    for state in &engine.state.players {
        println!("Player {} has {} life", state.id.0, state.life);
    }
    if let Some(choice) = &engine.state.pending_choice {
        println!("{}", choice.prompt);
    }
    for (index, action) in actions.iter().enumerate() {
        let label = match action {
            Action::Concede => "Concede".into(),
            Action::PassPriority => "Pass priority".into(),
            Action::PlayCard { card, .. } => format!("Play {}", card_name(engine, *card)),
            Action::ChooseTarget {
                target: TargetRef::Player(target),
                ..
            } => format!("Target player {}", target.0),
            Action::ChooseTarget {
                target: TargetRef::Card(card),
                ..
            } => format!("Target {}", card_name(engine, *card)),
        };
        println!("{}. {label}", index + 1);
    }
    loop {
        print!("Choose an action (q to quit) > ");
        io::stdout().flush().map_err(|error| error.to_string())?;
        let mut input = String::new();
        let bytes = io::stdin()
            .read_line(&mut input)
            .map_err(|error| error.to_string())?;
        if bytes == 0 || input.trim() == "q" {
            return Ok(None);
        }
        if let Some(action) = input
            .trim()
            .parse::<usize>()
            .ok()
            .and_then(|index| index.checked_sub(1))
            .and_then(|index| actions.get(index))
        {
            return Ok(Some(action.clone()));
        }
        println!("Enter one of the listed action numbers.");
    }
}

fn card_name(engine: &GameEngine, card: CardId) -> &str {
    engine
        .card_definition(card)
        .map_or("Unknown card", |definition| &definition.name)
}

fn print_events(engine: &GameEngine, events: &[Event]) -> Result<(), String> {
    for event in events {
        match event {
            Event::CardMoved { from, to, .. } if from.0.starts_with("deck@") => {
                if let Some((_, player)) = to.0.rsplit_once('@') {
                    println!("Player {player} drew a card");
                }
            }
            Event::CardPlayed { player, card } => {
                println!("Player {} played {}", player.0, card_name(engine, *card))
            }
            Event::LifeChanged { player, delta } => println!("Player {} life {delta:+}", player.0),
            Event::GameEnded {
                winner: Some(winner),
                reason,
            } => println!("Player {} wins. {reason}.", winner.0),
            Event::GameEnded {
                winner: None,
                reason,
            } => println!("Draw. {reason}."),
            Event::StackFailed { reason, .. } | Event::CommandFailed { reason } => {
                return Err(reason.clone());
            }
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cardinal::ids::ZoneId;
    use cardinal::model::command::{Command, EffectRef, StackItem};
    use std::collections::HashSet;

    #[test]
    fn only_the_caster_can_choose_an_existing_player() {
        let deck = &["fireball"; 4];
        let (mut engine, _) = start_with_decks(DEFAULT_SEED, &[deck, deck]).unwrap();
        for _ in 0..4 {
            engine
                .apply_action(engine.state.turn.priority_player, Action::PassPriority)
                .unwrap();
        }
        let caster = engine.state.turn.active_player;
        let opponent = PlayerId(1 - caster.0);
        let actions = engine.legal_actions(caster);
        let play = actions
            .into_iter()
            .find(|action| matches!(action, Action::PlayCard { .. }))
            .unwrap();
        let step = engine.apply_action(caster, play).unwrap();
        let choice = engine
            .state
            .pending_choice
            .as_ref()
            .expect("Fireball should ask for a target");
        let choice_id = choice.id;
        assert!(step.events.contains(&Event::ChoiceRequested {
            choice_id,
            player: caster
        }));
        assert_eq!(
            engine
                .state
                .player_zone(caster, "hand")
                .unwrap()
                .cards
                .len(),
            3
        );
        assert_eq!(engine.state.players[opponent.0 as usize].life, 20);

        let select = |target| Action::ChooseTarget { choice_id, target };
        let valid = select(TargetRef::Player(opponent));
        assert!(!engine.legal_actions(opponent).contains(&valid));
        assert!(engine.legal_actions(caster).contains(&valid));
        assert!(engine.apply_action(opponent, valid.clone()).is_err());
        assert!(
            engine
                .apply_action(caster, select(TargetRef::Player(PlayerId(9))))
                .is_err()
        );
        assert!(
            engine
                .apply_action(caster, select(TargetRef::Card(CardId(0))))
                .is_err()
        );
        assert!(engine.apply_action(caster, Action::PassPriority).is_err());

        engine.apply_action(caster, valid).unwrap();
        assert!(engine.state.pending_choice.is_none());
        assert!(engine.state.stack.is_empty());
        assert_eq!(engine.state.players[opponent.0 as usize].life, 17);
        assert_eq!(engine.state.players[caster.0 as usize].life, 20);
    }

    #[test]
    fn draw_step_loses_when_the_opening_hand_emptied_the_deck() {
        let deck = &["fireball"; 3];
        let (mut engine, _) = start_with_decks(DEFAULT_SEED, &[deck, deck]).unwrap();
        let active = engine.state.turn.active_player;
        engine.apply_action(active, Action::PassPriority).unwrap();
        let step = engine
            .apply_action(engine.state.turn.priority_player, Action::PassPriority)
            .unwrap();
        assert!(
            step.events
                .contains(&Event::DrawFromEmptyDeck { player: active })
        );
        assert!(matches!(
            step.events.last(),
            Some(Event::GameEnded { winner: Some(player), .. }) if *player != active
        ));
        assert!(engine.legal_actions(active).is_empty());
    }

    #[test]
    fn unsupported_commands_and_failed_effects_are_reported() {
        let (mut engine, _) = start_match(DEFAULT_SEED).unwrap();
        let player = engine.state.turn.active_player;
        let zone = ZoneId("deck@0");
        let before = engine
            .state
            .player_zone(PlayerId(0), "deck")
            .unwrap()
            .cards
            .clone();
        let events = cardinal::engine::events::commit_commands(
            &mut engine.state,
            &[Command::ShuffleZone { zone }],
        );
        assert!(
            matches!(events.as_slice(), [Event::CommandFailed { reason }] if reason.contains("unsupported"))
        );
        assert_eq!(
            engine.state.player_zone(PlayerId(0), "deck").unwrap().cards,
            before
        );
        engine.state.stack.push(StackItem {
            id: 1,
            source: None,
            controller: player,
            effect: EffectRef::Scripted("missing_script".into()),
        });
        let result = engine.apply_action(player, Action::PassPriority).unwrap();
        assert!(
            result
                .events
                .iter()
                .any(|event| matches!(event, Event::StackFailed { item_id: 1, .. }))
        );
        assert!(!result.events.contains(&Event::StackResolved { item_id: 1 }));
    }

    #[test]
    fn seeded_demo_wins_and_replays_the_same_actions() {
        let (mut engine, opening) = start_match(DEFAULT_SEED).unwrap();
        let (mut replay, replay_opening) = start_match(DEFAULT_SEED).unwrap();
        assert_eq!(opening, replay_opening);

        let initial_cards = |game: &GameEngine| {
            game.state
                .zones
                .iter()
                .flat_map(|zone| zone.cards.iter().copied())
                .collect::<Vec<_>>()
        };
        let ids = initial_cards(&engine);
        assert_eq!(ids, initial_cards(&replay));
        assert_eq!(ids.len(), 2 * DECK.len());
        assert_eq!(ids.iter().collect::<HashSet<_>>().len(), ids.len());
        assert!(
            ids.iter()
                .all(|&card| engine.card_definition(card).is_some())
        );

        let mut drew = false;
        let mut targeted = false;
        let mut damaged = false;
        for _ in 0..200 {
            let (player, actions) = next_actions(&engine);
            let action = demo_action(player, &actions).unwrap();
            let step = engine.apply_action(player, action.clone()).unwrap();
            assert_eq!(
                step.events,
                replay.apply_action(player, action).unwrap().events
            );
            for event in step.events {
                match event {
                    Event::CardMoved { from, to, .. }
                        if from.0.starts_with("deck@") && to.0.starts_with("hand@") =>
                    {
                        drew = true
                    }
                    Event::ChoiceResolved {
                        target: TargetRef::Player(target),
                        ..
                    } => {
                        assert_ne!(player, target);
                        targeted = true;
                    }
                    Event::LifeChanged {
                        player: target,
                        delta: -3,
                    } => {
                        assert_ne!(player, target);
                        damaged = true;
                    }
                    Event::StackFailed { reason, .. } | Event::CommandFailed { reason } => {
                        panic!("{reason}")
                    }
                    _ => {}
                }
            }
            if engine.state.ended.is_some() {
                break;
            }
        }
        let end = engine.state.ended.expect("reference match should end");
        let replay_end = replay.state.ended.expect("replay should end");
        let winner = end.winner.expect("reference match should have a winner");
        assert_eq!(Some(winner), replay_end.winner);
        assert_eq!(end.reason, replay_end.reason);
        assert_eq!(end.reason, "Life total reached 0");
        assert!(drew && targeted && damaged);
    }
}
