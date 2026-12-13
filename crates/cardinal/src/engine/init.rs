use crate::{
    ids::PlayerId, model::command::Command, rules::schema::Ruleset, state::gamestate::GameState,
    util::rng::GameRng,
};

/// Initialize a game by:
/// 1. Shuffling each player's deck
/// 2. Drawing starting hands
/// 3. Determining the first player
/// 4. Setting up the initial turn state
pub fn initialize_game(state: GameState, rules: &Ruleset, seed: u64) -> GameState {
    initialize(
        state,
        rules,
        seed,
        rules.turn.skip_first_turn_draw_for_first_player,
    )
}

pub(super) fn initialize(
    mut state: GameState,
    rules: &Ruleset,
    seed: u64,
    skip_first_player_opening_hand: bool,
) -> GameState {
    let mut rng = GameRng::new(seed);
    let num_players = state.players.len() as u32;

    // 1. Shuffle each player's deck
    for i in 0..num_players {
        let player_id = PlayerId(i as u8);
        shuffle_player_deck(&mut state, player_id, &mut rng);
    }

    // 2. Determine first player based on rule
    let first_player =
        determine_first_player(&rules.players.first_player_rule, num_players, &mut rng);
    state.turn.active_player = first_player;
    state.turn.priority_player = first_player;

    // 3. Draw starting hands
    let count = rules.players.starting_hand_size as u32;
    let draws: Vec<_> = (0..num_players)
        .map(|index| PlayerId(index as u8))
        .filter(|&player| !skip_first_player_opening_hand || player != first_player)
        .map(|player| Command::DrawCards { player, count })
        .collect();
    super::events::commit_with_hand_limit(&mut state, &draws, rules.players.max_hand_size);

    state
}

/// Shuffle a player's deck in-place using the provided RNG
fn shuffle_player_deck(state: &mut GameState, player: PlayerId, rng: &mut GameRng) {
    // Find the deck zone for this player
    let deck_zone_id_string = format!("deck@{}", player.0);
    let deck_zone = state
        .zones
        .iter_mut()
        .find(|z| z.id.0 == deck_zone_id_string);

    if let Some(zone) = deck_zone {
        // Fisher-Yates shuffle
        for i in (1..zone.cards.len()).rev() {
            let j: usize = rng.generate::<u32>() as usize % (i + 1);
            zone.cards.swap(i, j);
        }
    }
}

/// Determine which player goes first based on the rule
fn determine_first_player(rule: &str, num_players: u32, rng: &mut GameRng) -> PlayerId {
    match rule {
        "random" => {
            let idx: u32 = rng.generate::<u32>() % num_players;
            PlayerId(idx as u8)
        }
        "player_0" | "first" => PlayerId(0),
        "player_1" | "second" => {
            if num_players > 1 {
                PlayerId(1)
            } else {
                PlayerId(0)
            }
        }
        _ => {
            // Default to random if unknown rule
            let idx: u32 = rng.generate::<u32>() % num_players;
            PlayerId(idx as u8)
        }
    }
}
