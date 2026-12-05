use cardinal_kernel::{
    Action, GameEngine, GameState,
    engine::events::{commit_commands, try_commit_commands_with_rng},
    ids::{CardId, PlayerId, ZoneId},
    initialize_game, load_game_config,
    model::{
        action::TargetRef,
        command::{AllowedTargets, ChoiceKind, EffectRef, PendingChoice, StackItem},
        event::Event,
    },
    util::rng::GameRng,
};

fn rules() -> cardinal_kernel::Ruleset {
    load_game_config("../../rules.toml", None).expect("load TOML game")
}

#[test]
fn rng_aware_command_batch_is_deterministic_and_atomic() {
    let rules = rules();
    let mut original = GameState::from_ruleset(&rules);
    original
        .zones
        .iter_mut()
        .find(|zone| zone.id.0 == "deck@0")
        .unwrap()
        .cards = (1..=16).map(CardId).collect();
    let shuffle = cardinal_kernel::Command::ShuffleZone {
        zone: ZoneId("deck@0"),
    };
    let invalid = cardinal_kernel::Command::ShuffleZone {
        zone: ZoneId("missing"),
    };
    let mut state = original.clone();
    let mut rng = GameRng::new(42);

    assert!(
        try_commit_commands_with_rng(&mut state, &mut rng, &[shuffle.clone(), invalid],).is_err()
    );
    assert_eq!(
        state
            .zones
            .iter()
            .find(|zone| zone.id.0 == "deck@0")
            .unwrap()
            .cards,
        original
            .zones
            .iter()
            .find(|zone| zone.id.0 == "deck@0")
            .unwrap()
            .cards,
    );
    let events = try_commit_commands_with_rng(&mut state, &mut rng, &[shuffle.clone()]).unwrap();
    assert!(
        events
            .iter()
            .any(|event| matches!(event, Event::ZoneShuffled { zone } if zone.0 == "deck@0"))
    );

    let mut reference = original;
    let mut reference_rng = GameRng::new(42);
    try_commit_commands_with_rng(&mut reference, &mut reference_rng, &[shuffle]).unwrap();
    assert_eq!(
        state
            .zones
            .iter()
            .find(|zone| zone.id.0 == "deck@0")
            .unwrap()
            .cards,
        reference
            .zones
            .iter()
            .find(|zone| zone.id.0 == "deck@0")
            .unwrap()
            .cards,
    );
}

#[test]
fn legacy_commands_reject_shuffle_before_applying_the_batch() {
    let mut state = GameState::from_ruleset(&rules());
    let original_life = state.players[0].life;
    let commands = [
        cardinal_kernel::Command::ChangeLife {
            player: PlayerId(0),
            delta: -2,
        },
        cardinal_kernel::Command::ShuffleZone {
            zone: ZoneId("deck@0"),
        },
    ];
    let error = commit_commands(&mut state, &commands).unwrap_err();
    assert!(error.0.contains("without an RNG"));
    assert!(error.0.contains("try_commit_commands_with_rng"));
    assert_eq!(state.players[0].life, original_life);
}

#[test]
fn legacy_commands_still_apply_non_shuffle_batches() {
    let mut state = GameState::from_ruleset(&rules());
    let original_life = state.players[0].life;
    let events = commit_commands(
        &mut state,
        &[cardinal_kernel::Command::ChangeLife {
            player: PlayerId(0),
            delta: -2,
        }],
    )
    .unwrap();
    assert_eq!(state.players[0].life, original_life - 2);
    assert!(matches!(
        events.as_slice(),
        [Event::LifeChanged {
            player: PlayerId(0),
            delta: -2
        }]
    ));
}

#[test]
fn effect_targeting_a_missing_card_is_rejected_without_state_change() {
    let mut engine = GameEngine::from_ruleset(rules(), 42);
    engine.scripting.register_script(
        "invalid-target".to_string(),
        "fn execute_ability() { set_stats(999, 2, 2) }",
    ).unwrap();
    engine.state.stack.push(StackItem {
        id: 1,
        source: None,
        controller: PlayerId(0),
        effect: EffectRef::Scripted("invalid-target".to_string()),
    });

    let error = match engine.apply_action(PlayerId(0), Action::PassPriority) {
        Ok(_) => panic!("missing card target must be rejected"),
        Err(error) => error,
    };
    assert!(error.0.contains("Card 999"), "{error:?}");
    assert!(engine.state.card_instances.is_empty());
    assert_eq!(engine.state.turn.priority_passes, 0);
    assert_eq!(engine.state.stack.len(), 1);
}

#[test]
fn configuration_load_error_includes_the_source_and_cause() {
    let result = load_game_config(
        "../../rules.toml",
        Some(vec![cardinal_kernel::CardSource::File(
            "missing-card-source.toml".into(),
        )]),
    );
    let error = result.unwrap_err().0;
    assert!(error.contains("missing-card-source.toml"), "{error}");
    assert!(error.contains("Cannot access card source"), "{error}");
}

#[test]
fn toml_card_play_moves_one_copy_and_resolves_its_ability() {
    let rules = rules();
    let mut engine = GameEngine::from_ruleset(rules, 42);
    engine.state.turn.phase = cardinal_kernel::ids::PhaseId("main1");
    let hand = engine
        .state
        .zones
        .iter_mut()
        .find(|z| z.id.0 == "hand@0")
        .unwrap();
    hand.cards = vec![CardId(4), CardId(4)];

    let result = engine
        .apply_action(
            PlayerId(0),
            Action::PlayCard {
                card: CardId(4),
                from: ZoneId("hand@0"),
            },
        )
        .expect("play TOML card");

    assert_eq!(
        engine
            .state
            .zones
            .iter()
            .find(|z| z.id.0 == "hand@0")
            .unwrap()
            .cards,
        vec![CardId(4)]
    );
    assert_eq!(
        engine
            .state
            .zones
            .iter()
            .find(|z| z.id.0 == "field@0")
            .unwrap()
            .cards,
        vec![CardId(4)]
    );
    assert!(result.events.iter().any(|e| matches!(
        e,
        Event::CardMoved {
            card: CardId(4),
            ..
        }
    )));
    assert!(
        result
            .events
            .iter()
            .any(|e| matches!(e, Event::LifeChanged { delta: -2, .. }))
    );
}

#[test]
fn same_seed_initialization_produces_same_deck_and_hand() {
    let rules = rules();
    let mut state = GameState::from_ruleset(&rules);
    for zone in &mut state.zones {
        if zone.id.0.starts_with("deck@") {
            zone.cards = (1..=12).map(CardId).collect();
        }
    }
    let first = initialize_game(state.clone(), &rules, 42);
    let second = initialize_game(state, &rules, 42);
    for (a, b) in first.zones.iter().zip(&second.zones) {
        assert_eq!(a.cards, b.cards);
    }
    assert_eq!(first.turn.active_player, second.turn.active_player);
}

#[test]
fn initializing_a_full_hand_does_not_remove_cards_from_the_deck() {
    let mut rules = rules();
    rules.players.max_hand_size = 1;
    rules.players.starting_hand_size = 2;
    rules.players.first_player_rule = "player_0".to_string();
    rules.turn.skip_first_turn_draw_for_first_player = false;
    let mut state = GameState::from_ruleset(&rules);
    state
        .zones
        .iter_mut()
        .find(|z| z.id.0 == "hand@0")
        .unwrap()
        .cards
        .push(CardId(4));
    state
        .zones
        .iter_mut()
        .find(|z| z.id.0 == "deck@0")
        .unwrap()
        .cards
        .push(CardId(5));

    let state = initialize_game(state, &rules, 42);
    assert_eq!(
        state
            .zones
            .iter()
            .find(|z| z.id.0 == "hand@0")
            .unwrap()
            .cards,
        vec![CardId(4)]
    );
    assert_eq!(
        state
            .zones
            .iter()
            .find(|z| z.id.0 == "deck@0")
            .unwrap()
            .cards,
        vec![CardId(5)]
    );
}

#[test]
fn unknown_card_effect_is_reported_and_play_is_rolled_back() {
    let mut rules = rules();
    let card = rules.cards.iter_mut().find(|c| c.id == "4").unwrap();
    card.abilities[0].effect = "not_a_real_effect".to_string();
    let mut engine = GameEngine::from_ruleset(rules, 42);
    engine.state.turn.phase = cardinal_kernel::ids::PhaseId("main1");
    engine
        .state
        .zones
        .iter_mut()
        .find(|z| z.id.0 == "hand@0")
        .unwrap()
        .cards
        .push(CardId(4));
    let result = engine.apply_action(
        PlayerId(0),
        Action::PlayCard {
            card: CardId(4),
            from: ZoneId("hand@0"),
        },
    );
    let error = match result {
        Ok(_) => panic!("unknown effect must not succeed"),
        Err(error) => error,
    };
    assert!(error.0.contains("not_a_real_effect"), "{error:?}");
    assert_eq!(
        engine
            .state
            .zones
            .iter()
            .find(|z| z.id.0 == "hand@0")
            .unwrap()
            .cards,
        vec![CardId(4)]
    );
    assert!(
        engine
            .state
            .zones
            .iter()
            .find(|z| z.id.0 == "field@0")
            .unwrap()
            .cards
            .is_empty()
    );
}

#[test]
fn malformed_effect_parameter_is_not_replaced_by_a_default() {
    let mut rules = rules();
    let card = rules.cards.iter_mut().find(|c| c.id == "4").unwrap();
    card.abilities[0]
        .params
        .insert("amount".to_string(), "not-a-number".to_string());
    let mut engine = GameEngine::from_ruleset(rules, 42);
    engine.state.turn.phase = cardinal_kernel::ids::PhaseId("main1");
    engine
        .state
        .zones
        .iter_mut()
        .find(|z| z.id.0 == "hand@0")
        .unwrap()
        .cards
        .push(CardId(4));
    let error = match engine.apply_action(
        PlayerId(0),
        Action::PlayCard {
            card: CardId(4),
            from: ZoneId("hand@0"),
        },
    ) {
        Ok(_) => panic!("malformed amount must not succeed"),
        Err(error) => error,
    };
    assert!(
        error.0.contains("amount") && error.0.contains("not-a-number"),
        "{error:?}"
    );
    assert_eq!(
        engine
            .state
            .zones
            .iter()
            .find(|z| z.id.0 == "hand@0")
            .unwrap()
            .cards,
        vec![CardId(4)]
    );
}

#[test]
fn toml_mill_moves_the_requested_top_cards_to_graveyard() {
    let mut rules = rules();
    let card = rules.cards.iter_mut().find(|c| c.id == "4").unwrap();
    card.abilities[0].effect = "mill".to_string();
    card.abilities[0].params.remove("target");
    card.abilities[0]
        .params
        .insert("amount".to_string(), "2".to_string());
    let mut engine = GameEngine::from_ruleset(rules, 42);
    engine.state.turn.phase = cardinal_kernel::ids::PhaseId("main1");
    engine
        .state
        .zones
        .iter_mut()
        .find(|z| z.id.0 == "hand@0")
        .unwrap()
        .cards
        .push(CardId(4));
    engine
        .state
        .zones
        .iter_mut()
        .find(|z| z.id.0 == "deck@0")
        .unwrap()
        .cards = vec![CardId(1), CardId(2), CardId(3)];
    let result = engine
        .apply_action(
            PlayerId(0),
            Action::PlayCard {
                card: CardId(4),
                from: ZoneId("hand@0"),
            },
        )
        .unwrap();
    assert_eq!(
        engine
            .state
            .zones
            .iter()
            .find(|z| z.id.0 == "deck@0")
            .unwrap()
            .cards,
        vec![CardId(3)]
    );
    assert_eq!(
        engine
            .state
            .zones
            .iter()
            .find(|z| z.id.0 == "graveyard@0")
            .unwrap()
            .cards,
        vec![CardId(1), CardId(2)]
    );
    assert_eq!(
        result
            .events
            .iter()
            .filter(|e| matches!(e, Event::CardMoved { from, .. } if from.0 == "deck@0"))
            .count(),
        2
    );
}

#[test]
fn multiple_triggers_receive_distinct_stack_ids() {
    let mut rules = rules();
    let card = rules.cards.iter_mut().find(|c| c.id == "4").unwrap();
    card.abilities[0].effect = "gain_life".to_string();
    card.abilities[0].params.remove("target");
    card.abilities.push(card.abilities[0].clone());
    let mut engine = GameEngine::from_ruleset(rules, 42);
    engine.state.turn.phase = cardinal_kernel::ids::PhaseId("main1");
    engine
        .state
        .zones
        .iter_mut()
        .find(|z| z.id.0 == "hand@0")
        .unwrap()
        .cards
        .push(CardId(4));
    let result = engine
        .apply_action(
            PlayerId(0),
            Action::PlayCard {
                card: CardId(4),
                from: ZoneId("hand@0"),
            },
        )
        .unwrap();
    let ids: Vec<_> = result
        .events
        .iter()
        .filter_map(|event| match event {
            Event::StackPushed { item_id } => Some(*item_id),
            _ => None,
        })
        .collect();
    assert_eq!(ids.len(), 2);
    assert_ne!(ids[0], ids[1]);
}

#[test]
fn failed_effect_is_reported_without_committing_the_action() {
    let rules = rules();
    let mut engine = GameEngine::from_ruleset(rules, 42);
    engine.state.stack.push(StackItem {
        id: 7,
        source: None,
        controller: PlayerId(0),
        effect: EffectRef::Scripted("missing-script".to_string()),
    });

    let error = match engine.apply_action(PlayerId(0), Action::PassPriority) {
        Ok(_) => panic!("missing script must not succeed"),
        Err(error) => error,
    };
    assert!(error.0.contains("missing-script"), "{error:?}");
    assert_eq!(engine.state.turn.priority_player, PlayerId(0));
    assert_eq!(engine.state.turn.priority_passes, 0);
    assert_eq!(engine.state.stack.len(), 1);
}

#[test]
fn scripted_shuffles_advance_the_engine_rng_reproducibly() {
    fn run(seed: u64) -> (Vec<CardId>, Vec<CardId>) {
        let mut engine = GameEngine::from_ruleset(rules(), seed);
        engine
            .state
            .zones
            .iter_mut()
            .find(|z| z.id.0 == "deck@0")
            .unwrap()
            .cards = (1..=16).map(CardId).collect();
        engine
            .scripting
            .register_script(
                "shuffle".to_string(),
                r#"fn execute_ability() { [shuffle_zone(controller, "deck")] }"#,
            )
            .unwrap();
        let mut orders = Vec::new();
        for id in 1..=2 {
            engine.state.stack.push(StackItem {
                id,
                source: None,
                controller: PlayerId(0),
                effect: EffectRef::Scripted("shuffle".to_string()),
            });
            let player = engine.state.turn.priority_player;
            let result = engine.apply_action(player, Action::PassPriority).unwrap();
            assert!(
                result
                    .events
                    .iter()
                    .any(|e| matches!(e, Event::ZoneShuffled { zone } if zone.0 == "deck@0"))
            );
            orders.push(
                engine
                    .state
                    .zones
                    .iter()
                    .find(|z| z.id.0 == "deck@0")
                    .unwrap()
                    .cards
                    .clone(),
            );
        }
        (orders.remove(0), orders.remove(0))
    }

    let first = run(42);
    assert_eq!(first, run(42));
    assert_ne!(first.0, first.1);
    assert_ne!(first, run(43));
}

#[test]
fn failed_action_restores_rng_after_an_earlier_stack_effect() {
    fn setup() -> GameEngine {
        let mut engine = GameEngine::from_ruleset(rules(), 42);
        engine
            .state
            .zones
            .iter_mut()
            .find(|z| z.id.0 == "deck@0")
            .unwrap()
            .cards = (1..=16).map(CardId).collect();
        engine
            .scripting
            .register_script(
                "shuffle".to_string(),
                r#"fn execute_ability() { [shuffle_zone(controller, "deck")] }"#,
            )
            .unwrap();
        engine
    }
    let shuffle = StackItem {
        id: 2,
        source: None,
        controller: PlayerId(0),
        effect: EffectRef::Scripted("shuffle".to_string()),
    };
    let mut engine = setup();
    engine.state.stack.push(StackItem {
        id: 1,
        source: None,
        controller: PlayerId(0),
        effect: EffectRef::Scripted("missing".to_string()),
    });
    engine.state.stack.push(shuffle.clone());
    assert!(
        engine
            .apply_action(PlayerId(0), Action::PassPriority)
            .is_err()
    );
    engine.state.stack.remove(0);
    engine
        .apply_action(PlayerId(0), Action::PassPriority)
        .unwrap();

    let mut reference = setup();
    reference.state.stack.push(shuffle);
    reference
        .apply_action(PlayerId(0), Action::PassPriority)
        .unwrap();
    assert_eq!(
        engine
            .state
            .zones
            .iter()
            .find(|z| z.id.0 == "deck@0")
            .unwrap()
            .cards,
        reference
            .state
            .zones
            .iter()
            .find(|z| z.id.0 == "deck@0")
            .unwrap()
            .cards,
    );
}

#[test]
fn pending_choice_blocks_other_actions_and_unsupported_selection_is_reported() {
    let mut engine = GameEngine::from_ruleset(rules(), 42);
    engine.state.pending_choice = Some(PendingChoice {
        id: 1,
        prompt: "Choose a player".to_string(),
        kind: ChoiceKind::ChooseTarget {
            allowed: AllowedTargets::AnyPlayer,
        },
    });

    assert!(
        engine
            .apply_action(PlayerId(0), Action::PassPriority)
            .is_err()
    );
    assert!(
        engine
            .apply_action(
                PlayerId(0),
                Action::ChooseTarget {
                    choice_id: 1,
                    target: TargetRef::Player(PlayerId(1))
                },
            )
            .is_err()
    );
    assert!(engine.state.pending_choice.is_some());
}

#[test]
fn nonexistent_player_cannot_concede() {
    let mut engine = GameEngine::from_ruleset(rules(), 42);
    assert!(engine.apply_action(PlayerId(99), Action::Concede).is_err());
    assert!(engine.state.ended.is_none());
}
