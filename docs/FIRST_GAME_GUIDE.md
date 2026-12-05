# Your First Cardinal Game

This walkthrough runs the repository's small example game, checks its rules
and cards, and shows where to make a first change. Run the validation commands
from the repository root. The example is a local, two-player learning scaffold,
not a finished commercial game or production-ready client.

## 1. Check the example assets

The sample is under `test-game/`: `rules.toml` describes the game structure,
and `cards/` contains the card definitions. Validate them before launching:

```bash
cargo run --bin cardinal-cli -- validate rules test-game/rules.toml
cargo run --bin cardinal-cli -- validate cards-dir test-game/cards/
```

Each command should finish with `Asset validation passed`. To check an
individual card, for example:

```bash
cargo run --bin cardinal-cli -- validate card test-game/cards/goblin_warrior.toml
```

## 2. Start and play a short demo

```bash
cargo run --bin test-game
```

The example initializes a game from `test-game/rules.toml`, loads cards from
`test-game/cards/`, and uses seed `42` so the initial setup is reproducible.
At the prompt, `help` lists commands and `state` shows the turn, players, life
totals, and zones. `cards` lists the loaded card IDs and their descriptions.
Both players' hands are visible in this local demo.

The sample starts before its main phase. Enter `pass` four times to advance
through the initial steps, then inspect the state again. `pass` acts for
whichever player currently has priority; use `state` to see the active and
priority player. The command sequence below demonstrates the flow:

```text
help
cards
pass
pass
pass
pass
state
play 3
state
quit
```

Card `3` is Healing Potion; it gains 3 life for the active player. The game
prints the emitted events and the updated state after a successful action.
Card `1` (Unstable Flame) instead makes its controller lose 3 life. `play`
uses the active player's hand, so it takes a numeric card ID, not a player ID.
Type `quit` to exit; end-of-file also exits.

The game accepts `concede <player-id>` to concede for a player. The `choose`
command syntax is available, but the kernel does not yet resolve pending
target choices.

## 3. Make a small change

Start with `test-game/cards/healing_potion.toml`. The TOML fields `id`,
`name`, `card_type`, `cost`, and `description` describe the card; optional
`[stats]` and `[[abilities]]` sections add card data and effects. For example,
change the ability's `amount = "3"` to `amount = "5"`, save the file, and
validate it:

```bash
cargo run --bin cardinal-cli -- validate card test-game/cards/healing_potion.toml
cargo run --bin cardinal-cli -- validate cards-dir test-game/cards/
```

Run the game again, enter `pass` four times, then `play 3`. Inspect the
`LifeChanged` event to see the effect applied at runtime; with the original
sample value, it reports a life change of 3. Restore the sample value if you
want to keep the repository example unchanged.

To add a card, create another `.toml` file in `test-game/cards/` with an ID
that is a unique number (for example, `"4"`), then validate the file and
directory. This example builds each player's demo deck from the loaded card
definitions: each distinct card ID is included once for each player, rather
than using a separately configurable deck list. The same definition IDs are
reused in both players' decks; they are not unique per-copy instance IDs.

Game-wide settings belong in `test-game/rules.toml`: player defaults, turn
phases and steps, zones, resources, actions, and the declared win/loss
conditions. Card files refer to the concepts declared by the rules. The sample
requires at least three distinct card definitions for its starting deck and
starting hand, and the IDs used by the demo must be unique numeric values.
A successful TOML validation confirms that the file can be parsed and passes
the validator's checks; it does not prove that every declared rule is enforced
by the engine or that a card interaction has the intended gameplay result.

## Troubleshooting

- **A validation command cannot find `test-game/...`:** run it from the
  repository root. The `test-game` executable locates its own example files
  relative to the package, but the CLI validation paths above are root-relative.
- **TOML parse or validation error:** validate the exact rules/card path shown
  in the error. Check spelling, TOML section syntax, and required fields.
- **Startup says there are not enough card definitions:** keep at least three
  cards in the sample's `cards/` directory and ensure each card ID is numeric
  and unique. The demo also needs enough definitions for the configured
  starting hand.
- **A card ID is unknown or the card has no definition:** check the `cards`
  command and the card's numeric `id`; the `play` argument is that ID.
- **A play is rejected before the main phase:** use `state`, then pass priority
  through the initial steps. An action can still be rejected if the current
  phase, player, or zone is not legal; read the printed error and state.
- **A play appears to ignore its cost:** the kernel does not enforce costs.
  A card's `cost` is displayed as data only.
- **No automatic draw occurs on a new turn:** the kernel does not implement
  automatic turn-start draws.
- **An error appears at the prompt:** invalid commands and rejected actions
  print an error and return to the prompt; type `help` for valid syntax.
- **You are waiting for an opponent:** this is a local two-player demo with no
  opponent AI. The single console advances priority for the player shown by
  `state`; `pass` uses the current priority player automatically, while `play`
  uses the active player's hand.

## Current limitations

**Kernel:** Costs and automatic turn-start draws are not enforced. Draw effects
do not enforce the configured hand limit. Choice-based targeting and discard
are unsupported; builtin and scripted pump and token creation return errors
because their duration or type is not represented in state.
Effects currently resolve immediately. Card IDs identify definitions rather
than unique copies, so per-card instance data is shared by copies with the
same ID. A play moves a card to the configured target zone; the engine does not
automatically send spells to the graveyard.

**Demo:** Both hands are visible, each deck contains one of each loaded card,
and the sample config moves every played card to the field. There is no
opponent AI, networking, persistence, or deck builder.

For the CLI's actual commands and asset validation options, see
[CLI Usage Guide](CLI_USAGE_GUIDE.md). For the larger game model and rules
configuration, see [Detailed README](README_DETAILED.md).
