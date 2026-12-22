# midway-replays

Reads Dota 2 Midway of Madness replays and saves what each player ended with: souvenirs, items with their Augments, lives, rerolls, tomes and tickets, plus the game's difficulty, round and stars. The hero pages on guzz.in show it.

- `.github/workflows/update.yml` runs every hour. It needs no keys or secrets.
- `update.mjs` finds games [OpenDota](https://www.opendota.com) has already processed, downloads up to 12 replays, and deletes each one after reading it. It keeps the newest 10 wins and 10 losses for each hero.
- `src/main.rs` reads one unpacked replay and prints JSON.
- The results are on the `data` branch, which only ever has one commit: `index.json` lists the games and `games/<match id>.json` has the details. No player names or Steam IDs are saved.

To read a replay yourself: `cargo run --release -- game.dem`

GitHub pauses the schedule if the repo has no commits for 60 days. Turn it back on from the Actions tab.
