use cardinal_kernel::{
    engine::{cards::{build_registry, generate_ability_commands}, effect_executor::execute_effect, scripting::RhaiEngine},
    ids::{CardId, PhaseId, PlayerId, StepId, ZoneId},
    model::command::{Command, EffectRef},
    rules::schema::{CardAbility, CardDef},
    state::gamestate::{GameState, PlayerState, TurnState, ZoneState},
};
use std::collections::HashMap;

fn game_state() -> GameState {
    GameState {
        turn: TurnState {
            number: 1,
            active_player: PlayerId(0),
            priority_player: PlayerId(0),
            phase: PhaseId("main"),
            step: StepId("main"),
            priority_passes: 0,
        },
        players: vec![
            PlayerState {
                id: PlayerId(0),
                life: 20,
                resources: HashMap::new(),
            },
            PlayerState {
                id: PlayerId(1),
                life: 20,
                resources: HashMap::new(),
            },
        ],
        zones: vec![
            ZoneState {
                id: ZoneId("deck@0"),
                owner: Some(PlayerId(0)),
                cards: vec![CardId(10), CardId(11), CardId(12)],
            },
            ZoneState {
                id: ZoneId("hand@0"),
                owner: Some(PlayerId(0)),
                cards: vec![],
            },
            ZoneState {
                id: ZoneId("graveyard@0"),
                owner: Some(PlayerId(0)),
                cards: vec![],
            },
            ZoneState {
                id: ZoneId("deck@1"),
                owner: Some(PlayerId(1)),
                cards: vec![CardId(20), CardId(21)],
            },
            ZoneState {
                id: ZoneId("hand@1"),
                owner: Some(PlayerId(1)),
                cards: vec![],
            },
            ZoneState {
                id: ZoneId("graveyard@1"),
                owner: Some(PlayerId(1)),
                cards: vec![],
            },
        ],
        stack: vec![],
        pending_choice: None,
        ended: None,
        card_instances: HashMap::new(),
    }
}

fn assert_move(command: &Command, card_id: u32, from: &str, to: &str) {
    assert!(matches!(
        command,
        Command::MoveCard { card, from: source, to: destination }
            if *card == CardId(card_id)
                && source.0 == from
                && destination.0 == to
    ));
}

#[test]
fn builtin_draw_and_mill_move_top_cards_for_the_selected_player() {
    let state = game_state();

    let draw = execute_effect(
        &EffectRef::Builtin("draw_2_player_1"),
        None,
        PlayerId(0),
        &state,
        None,
    )
    .expect("draw should produce movement commands");
    assert_eq!(draw.len(), 2);
    assert_move(&draw[0], 20, "deck@1", "hand@1");
    assert_move(&draw[1], 21, "deck@1", "hand@1");

    let mill = execute_effect(
        &EffectRef::Builtin("mill_2"),
        None,
        PlayerId(0),
        &state,
        None,
    )
    .expect("mill should produce movement commands");
    assert_eq!(mill.len(), 2);
    assert_move(&mill[0], 10, "deck@0", "graveyard@0");
    assert_move(&mill[1], 11, "deck@0", "graveyard@0");
}

#[test]
fn scripted_draw_and_mill_account_for_prior_generated_movements() {
    let mut scripting = RhaiEngine::new();
    scripting
        .register_script(
            "sequence".to_string(),
            r#"
                fn execute_ability() {
                    [draw_cards(0, 1), mill_cards(0, 1), draw_cards(0, 2)]
                }
            "#,
        )
        .expect("script should compile");

    let mut state = game_state();
    state.zones[0].cards[1] = CardId(10);
    let commands = execute_effect(
        &EffectRef::Scripted("sequence".to_string()),
        None,
        PlayerId(0),
        &state,
        Some(&scripting),
    )
    .expect("scripted sequence should execute");

    assert_eq!(commands.len(), 3);
    assert_move(&commands[0], 10, "deck@0", "hand@0");
    assert_move(&commands[1], 10, "deck@0", "graveyard@0");
    assert_move(&commands[2], 12, "deck@0", "hand@0");
}

#[test]
fn scripted_shuffle_resolves_the_player_owned_zone() {
    let mut scripting = RhaiEngine::new();
    scripting
        .register_script(
            "shuffle".to_string(),
            r#"
                fn execute_ability() {
                    shuffle_zone(1, "deck")
                }
            "#,
        )
        .expect("script should compile");

    let commands = execute_effect(
        &EffectRef::Scripted("shuffle".to_string()),
        None,
        PlayerId(0),
        &game_state(),
        Some(&scripting),
    )
    .expect("shuffle should resolve the selected player's zone");
    assert!(matches!(
        &commands[..],
        [Command::ShuffleZone { zone }] if zone == &ZoneId("deck@1")
    ));
}

#[test]
fn draw_moves_only_available_cards_including_duplicate_card_ids() {
    let state = game_state();
    let commands = execute_effect(
        &EffectRef::Builtin("draw_9"),
        None,
        PlayerId(0),
        &state,
        None,
    )
    .expect("an exhausted deck should draw the cards that remain");
    assert_eq!(commands.len(), 3);

    let mut duplicate_state = game_state();
    duplicate_state.zones[0].cards.insert(1, CardId(10));
    let commands = execute_effect(
        &EffectRef::Builtin("draw_2"),
        None,
        PlayerId(0),
        &duplicate_state,
        None,
    )
    .expect("duplicate IDs should each produce a movement");
    assert_eq!(commands.len(), 2);
    assert_move(&commands[0], 10, "deck@0", "hand@0");
    assert_move(&commands[1], 10, "deck@0", "hand@0");
}

#[test]
fn scripted_shuffle_then_draw_is_rejected_as_order_dependent() {
    let mut scripting = RhaiEngine::new();
    scripting
        .register_script(
            "shuffle_then_draw".to_string(),
            r#"
                fn execute_ability() {
                    [shuffle_zone(0, "deck"), draw_cards(0, 1)]
                }
            "#,
        )
        .expect("script should compile");

    let error = execute_effect(
        &EffectRef::Scripted("shuffle_then_draw".to_string()),
        None,
        PlayerId(0),
        &game_state(),
        Some(&scripting),
    )
    .expect_err("draw order cannot be predicted after a queued shuffle");
    assert!(error.0.contains("cannot draw after shuffling"));
}

#[test]
fn scripted_move_then_draw_cannot_use_stale_deck_state() {
    let mut scripting = RhaiEngine::new();
    scripting
        .register_script(
            "move_then_draw".to_string(),
            r#"
                fn execute_ability() {
                    [move_card(10, "deck@0", "graveyard@0"), draw_cards(0, 1)]
                }
            "#,
        )
        .expect("script should compile");

    let error = execute_effect(
        &EffectRef::Scripted("move_then_draw".to_string()),
        None,
        PlayerId(0),
        &game_state(),
        Some(&scripting),
    )
    .expect_err("explicit deck movement must not use a stale deck snapshot");
    assert!(error.0.contains("explicit movement"));
}

#[test]
fn discard_and_unresolved_builtin_damage_fail_explicitly() {
    let state = game_state();
    let mut scripting = RhaiEngine::new();
    scripting
        .register_script(
            "discard".to_string(),
            r#"
                fn execute_ability() {
                    discard_cards(0, 1)
                }

            "#,
        )
        .expect("script should compile");

    let discard = execute_effect(
        &EffectRef::Scripted("discard".to_string()),
        None,
        PlayerId(0),
        &state,
        Some(&scripting),
    )
    .expect_err("discard must not silently choose a card");
    assert!(discard.0.contains("explicit choice"));

    let damage = execute_effect(
        &EffectRef::Builtin("damage_2"),
        None,
        PlayerId(0),
        &state,
        None,
    )
    .expect_err("builtin damage must not guess a target");
    assert!(damage.0.contains("explicit target"));

    let targeted_damage = execute_effect(
        &EffectRef::Builtin("damage_2_target_opponent"),
        None,
        PlayerId(0),
        &state,
        None,
    )
    .expect("an explicit opponent target should resolve in a two-player game");
    assert!(matches!(
        &targeted_damage[..],
        [Command::ChangeLife { player: PlayerId(1), delta: -2 }]
    ));

    let numeric_target = execute_effect(
        &EffectRef::Builtin("damage_1_target_0"),
        None,
        PlayerId(1),
        &state,
        None,
    )
    .expect("an explicit numeric target should resolve");
    assert!(matches!(
        &numeric_target[..],
        [Command::ChangeLife { player: PlayerId(0), delta: -1 }]
    ));

    let invalid_count = execute_effect(
        &EffectRef::Builtin("draw_0"),
        None,
        PlayerId(0),
        &state,
        None,
    )
    .expect_err("zero draw count is invalid");
    assert!(invalid_count.0.contains("zero count"));
}

fn converted_effect(kind: &str, params: &[(&str, &str)]) -> EffectRef {
    let card = CardDef {
        id: "10".into(),
        name: "Test".into(),
        card_type: "spell".into(),
        cost: None,
        description: None,
        abilities: vec![CardAbility {
            trigger: "on_play".into(),
            effect: kind.into(),
            params: params.iter().map(|(key, value)| ((*key).into(), (*value).into())).collect(),
        }],
        script_path: None,
        keywords: vec![],
        stats: HashMap::new(),
    };
    let mut next_id = 0;
    let commands = generate_ability_commands(
        CardId(10), "on_play", PlayerId(0), &build_registry(&[card]), &mut next_id,
    );
    match &commands[..] {
        [Command::PushStack { item }] => item.effect.clone(),
        _ => panic!("expected one effect"),
    }
}

#[test]
fn conversion_preserves_explicit_draw_and_mill_player() {
    for (kind, destination) in [("draw", "hand@1"), ("mill", "graveyard@1")] {
        let effect = converted_effect(kind, &[("amount", "1"), ("player", "1")]);
        let commands = execute_effect(&effect, None, PlayerId(0), &game_state(), None).unwrap();
        assert_eq!(commands.len(), 1);
        assert_move(&commands[0], 20, "deck@1", destination);
    }
}

#[test]
fn unsupported_conversion_parameters_and_ambiguous_zone_encoding_error() {
    for (kind, params, expected) in [
        ("gain_life", vec![("player", "1")], "player"),
        ("draw", vec![("target", "opponent")], "target"),
        ("pump", vec![("duration", "turn")], "duration"),
        ("create_token", vec![("zone", "battle_field")], "underscore"),
        ("move_card", vec![("from_zone", "my_hand")], "underscore"),
        ("script:test", vec![("target", "1")], "target"),
    ] {
        let effect = converted_effect(kind, &params);
        let error = execute_effect(&effect, None, PlayerId(0), &game_state(), None).unwrap_err();
        assert!(error.0.contains(expected), "{}", error.0);
    }
}

#[test]
fn scripted_pump_and_unrecognized_fields_fail_instead_of_guessing() {
    let mut scripting = RhaiEngine::new();
    for (name, body, expected) in [
        ("pump", "pump_creature(10, 2, 2)", "duration"),
        ("duration", r#"#{ type: "pump", card: 10, power: 2, toughness: 2, duration: "turn" }"#, "duration"),
        ("target", r#"#{ type: "gain_life", player: 0, amount: 2, target: 1 }"#, "target"),
    ] {
        scripting.register_script(name.into(), &format!("fn execute_ability() {{ {} }}", body)).unwrap();
        let error = execute_effect(
            &EffectRef::Scripted(name.into()), None, PlayerId(0), &game_state(), Some(&scripting),
        ).unwrap_err();
        assert!(error.0.contains(expected), "{}", error.0);
    }
}

#[test]
fn malformed_builtin_life_targets_and_extra_stats_fields_are_rejected() {
    for effect in [
        "lose_life_2_player_bad",
        "set_life_5_player_1_player_0",
        "set_stats_10_1_2_extra",
    ] {
        assert!(execute_effect(&EffectRef::Builtin(effect), None, PlayerId(0), &game_state(), None).is_err(), "{effect}");
    }

}

#[test]
fn missing_or_unrepresentable_script_source_is_not_silently_card_zero() {
        let mut scripting = RhaiEngine::new();
        scripting.register_script(
            "source".into(), "fn execute_ability() { set_stats(source_card, 1, 1) }",
        ).unwrap();
        for source in [None, Some(CardId(u32::MAX))] {
            let error = execute_effect(
                &EffectRef::Scripted("source".into()), source, PlayerId(0), &game_state(), Some(&scripting),
            ).unwrap_err();
            assert!(error.0.contains("source"), "{}", error.0);
        }
    }

#[test]
fn token_effects_do_not_succeed_without_token_identity_in_state() {
        let mut scripting = RhaiEngine::new();
        scripting.register_script(
            "token".into(), r#"fn execute_ability() { create_token(0, "soldier", "hand@0") }"#,
        ).unwrap();
        for effect in [
            EffectRef::Builtin("create_token_0_soldier_hand@0"),
            EffectRef::Scripted("token".into()),
        ] {
            let error = execute_effect(&effect, None, PlayerId(0), &game_state(), Some(&scripting)).unwrap_err();
            assert!(error.0.contains("token type"), "{}", error.0);
    }
}
