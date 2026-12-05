use cardinal::ids::{CardId, PlayerId};
use cardinal::model::action::TargetRef;
use cardinal::{Action, GameEngine, GameState, Ruleset};
use std::collections::HashSet;
use std::io::{self, BufRead, Write};
use std::path::Path;

const SEED: u64 = 42;

fn main() {
    if let Err(error) = run() {
        eprintln!("Error: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    if let Some(arg) = args.next() {
        if (arg == "--help" || arg == "-h") && args.next().is_none() {
            print_help();
            return Ok(());
        }
        return Err(format!("unknown argument '{arg}'; use --help"));
    }

    let rules_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("rules.toml");
    let rules = cardinal::load_game_config(&rules_path, None)
        .map_err(|error| format!("loading {}: {}", rules_path.display(), error.0))?;
    let state = populate_decks(&rules)?;
    let state = cardinal::initialize_game(state, &rules, SEED);
    let mut engine = GameEngine::new(rules, SEED, state);

    println!(
        "{} — seed {SEED}; {} card definitions loaded",
        engine.rules.game.name,
        engine.cards.len()
    );
    println!(
        "Local demo: all hands are visible. Costs are not enforced; target choice resolution is not implemented."
    );
    println!(
        "Actions resolve immediately; automatic turn draws are not implemented. Type 'help' for commands."
    );
    display_state(&engine);

    let stdin = io::stdin();
    let mut input = stdin.lock();
    let mut line = String::new();
    loop {
        print!("> ");
        io::stdout()
            .flush()
            .map_err(|error| format!("writing prompt: {error}"))?;
        line.clear();
        if input
            .read_line(&mut line)
            .map_err(|error| format!("reading input: {error}"))?
            == 0
        {
            println!("End of input.");
            break;
        }
        match handle_line(&mut engine, line.trim()) {
            Ok(true) => break,
            Ok(false) => {}
            Err(error) => println!("Error: {error}"),
        }
    }
    Ok(())
}

fn populate_decks(rules: &Ruleset) -> Result<GameState, String> {
    let mut ids = Vec::new();
    let mut seen = HashSet::new();
    for card in &rules.cards {
        let id = card
            .id
            .parse::<u32>()
            .map_err(|_| format!("card '{}' has non-numeric ID '{}'", card.name, card.id))?;
        if !seen.insert(id) {
            return Err(format!("card ID {id} is not unique as a number"));
        }
        ids.push(CardId(id));
    }
    ids.sort_by_key(|id| id.0);
    if ids.len() < rules.players.min_deck_size || ids.len() < rules.players.starting_hand_size {
        return Err("not enough distinct card definitions for a starting deck and hand".into());
    }
    if ids.len() > rules.players.max_deck_size {
        return Err("too many card definitions for a starting deck".into());
    }
    let mut state = GameState::from_ruleset(rules);
    for player in &state.players {
        let deck_name = format!("deck@{}", player.id.0);
        let deck = state
            .zones
            .iter_mut()
            .find(|zone| zone.id.0 == deck_name)
            .ok_or_else(|| format!("missing player deck zone '{deck_name}'"))?;
        deck.cards.clone_from(&ids);
    }
    Ok(state)
}

fn handle_line(engine: &mut GameEngine, line: &str) -> Result<bool, String> {
    let words: Vec<_> = line.split_whitespace().collect();
    let (player, action) = match words.as_slice() {
        [] => return Ok(false),
        ["quit"] | ["exit"] => return Ok(true),
        ["help"] => {
            print_help();
            return Ok(false);
        }
        ["state"] => {
            display_state(engine);
            return Ok(false);
        }
        ["cards"] => {
            let mut cards: Vec<_> = engine.cards.iter().collect();
            cards.sort_by_key(|(id, _)| *id);
            for (id, card) in cards {
                println!(
                    "{id}: {} [{}; cost {}] — {}",
                    card.name,
                    card.card_type,
                    card.cost.as_deref().unwrap_or("none"),
                    card.description.as_deref().unwrap_or("no description")
                );
            }
            return Ok(false);
        }
        ["pass"] => (engine.state.turn.priority_player, Action::PassPriority),
        ["play", card] => {
            let card = CardId(parse_number(card, "card ID")?);
            let player = engine.state.turn.active_player;
            let hand_name = format!("hand@{}", player.0);
            let hand = engine
                .state
                .zones
                .iter()
                .find(|zone| zone.id.0 == hand_name)
                .ok_or_else(|| format!("missing player hand zone '{hand_name}'"))?;
            (
                player,
                Action::PlayCard {
                    card,
                    from: hand.id.clone(),
                },
            )
        }
        ["concede", player] => {
            let player = parse_player(engine, player)?;
            (player, Action::Concede)
        }
        ["choose", player, choice, kind, target] => {
            let player = parse_player(engine, player)?;
            let choice_id = parse_number(choice, "choice ID")?;
            let target = match *kind {
                "player" => TargetRef::Player(parse_player(engine, target)?),
                "card" => TargetRef::Card(CardId(parse_number(target, "card ID")?)),
                _ => return Err("target kind must be 'player' or 'card'".into()),
            };
            (player, Action::ChooseTarget { choice_id, target })
        }
        _ => return Err("invalid command; type 'help' for usage".into()),
    };
    let result = engine
        .apply_action(player, action)
        .map_err(|error| error.0)?;
    for event in result.events {
        println!("Event: {event:?}");
    }
    display_state(engine);
    Ok(false)
}

fn parse_number<T: std::str::FromStr>(input: &str, label: &str) -> Result<T, String> {
    input
        .parse()
        .map_err(|_| format!("invalid {label}: '{input}'"))
}

fn parse_player(engine: &GameEngine, input: &str) -> Result<PlayerId, String> {
    let player = PlayerId(parse_number(input, "player ID")?);
    if engine.state.players.iter().any(|entry| entry.id == player) {
        Ok(player)
    } else {
        Err(format!("unknown player ID: {}", player.0))
    }
}

fn print_help() {
    println!(
        "Commands:\n  state                      Show all zones and turn state\n  cards                      List loaded card definitions\n  pass                       Pass for the priority player\n  play <card-id>             Play from the active player's hand\n  concede <player-id>        Concede for a player\n  choose <player-id> <choice-id> <player|card> <target-id>\n                             Submit a target choice (resolution is not implemented)\n  help                       Show this help\n  quit                       Exit"
    );
}

fn display_state(engine: &GameEngine) {
    let turn = &engine.state.turn;
    println!(
        "Turn {}: phase {}, step {}; active player {}, priority player {}",
        turn.number, turn.phase.0, turn.step.0, turn.active_player.0, turn.priority_player.0
    );
    for player in &engine.state.players {
        println!("Player {}: life {}", player.id.0, player.life);
        for zone in engine
            .state
            .zones
            .iter()
            .filter(|zone| zone.owner == Some(player.id))
        {
            let cards = zone
                .cards
                .iter()
                .map(|id| match engine.cards.get(&id.0) {
                    Some(card) => format!("{} ({})", id.0, card.name),
                    None => format!("{} (unknown)", id.0),
                })
                .collect::<Vec<_>>()
                .join(", ");
            println!("  {}: [{}]", zone.id.0, cards);
        }
    }
    for zone in engine
        .state
        .zones
        .iter()
        .filter(|zone| zone.owner.is_none())
    {
        println!("  {}: {:?}", zone.id.0, zone.cards);
    }
    if let Some(choice) = &engine.state.pending_choice {
        println!(
            "Pending choice {}: {} ({:?})",
            choice.id, choice.prompt, choice.kind
        );
    }
    if let Some(end) = &engine.state.ended {
        println!("Game ended: {}; winner: {:?}", end.reason, end.winner);
    }
}
