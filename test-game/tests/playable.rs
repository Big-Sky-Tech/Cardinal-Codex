use std::io::Write;
use std::process::{Command, Stdio};

fn play(input: &str) -> String {
    let mut child = Command::new(env!("CARGO_BIN_EXE_test-game"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start test-game");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(input.as_bytes())
        .expect("write commands");
    let output = child.wait_with_output().expect("wait for test-game");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("UTF-8 output")
}

#[test]
fn loaded_cards_play_and_resolve_abilities_deterministically() {
    let commands = "cards\npass\npass\npass\npass\nplay 3\nplay 1\nconcede 0\n";
    let output = play(commands);
    assert_eq!(output, play(commands));
    assert!(output.contains("3 card definitions loaded"));
    assert!(output.contains("3: Healing Potion"));
    assert!(output.contains("phase: PhaseId(\"main\")"));
    assert!(output.contains("CardPlayed { player: PlayerId(0), card: CardId(3) }"));
    assert!(output.contains("LifeChanged { player: PlayerId(0), delta: 3 }"));
    assert!(output.contains("LifeChanged { player: PlayerId(0), delta: -3 }"));
    assert!(output.contains("StackResolved"));
    assert!(output.contains("GameEnded"));
    assert!(output.contains("End of input."));
}

#[test]
fn illegal_and_malformed_commands_are_reported_without_stopping() {
    let output =
        play("play 3\npass\npass\npass\npass\nplay 999\nconcede 99\nchoose 0 1 player 1\nquit\n");
    assert!(output.contains("does not allow card plays"));
    assert!(output.contains("Card is not in the specified source zone"));
    assert!(output.contains("unknown player ID: 99"));
    assert!(output.contains("No pending choice"));
    assert!(output.contains("phase: PhaseId(\"main\")"));
}

#[test]
fn passes_advance_to_the_next_players_turn() {
    let output = play("pass\npass\npass\npass\npass\npass\npass\npass\nstate\nquit\n");
    assert!(output.contains("Turn 2: phase start, step untap; active player 1, priority player 1"));
}
