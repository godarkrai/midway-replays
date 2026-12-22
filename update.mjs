// Finds Midway of Madness games that OpenDota has already processed, reads their replays and saves
// what each player ended with into data/. Run by .github/workflows/update.yml; needs no keys.
//
//   data/index.json       every saved game, newest first
//   data/games/<id>.json  what the replay reader found in one game
import { execFile } from "node:child_process";
import { createWriteStream } from "node:fs";
import { mkdir, mkdtemp, open, readFile, readdir, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { Readable } from "node:stream";
import { pipeline } from "node:stream/promises";
import { promisify } from "node:util";

const run = promisify(execFile);
const READER = process.env.READER || "target/release/midway-replays";
const DATA = process.env.DATA || "data";
const MAX_REPLAYS = Number(process.env.MAX_REPLAYS || 12); // per run, about 25 MB each
const KEEP = 10; // newest wins to keep for each hero. Losses saved before the job went wins-only stay too
const PAGES = 10; // of OpenDota's processed games, 100 per page
const MIDWAY = 19; // game_mode
const REPLAY_URL = /^https?:\/\/replay\d+\.valve\.net\/570\/\d+_\d+\.dem\.bz2$/;

const RETRY_AFTER = (process.env.RETRY_AFTER || "20,70").split(",").map(Number); // seconds

async function openDota(path, tries = 0) {
  const res = await fetch("https://api.opendota.com/api/" + path, { signal: AbortSignal.timeout(30000) });
  if ((res.status === 429 || res.status >= 500) && tries < RETRY_AFTER.length) {
    await new Promise((done) => setTimeout(done, RETRY_AFTER[tries] * 1000));
    return openDota(path, tries + 1);
  }
  if (!res.ok) throw new Error(`OpenDota answered ${res.status} for ${path.slice(0, 60)}`);
  return res.json();
}

/** Midway wins among OpenDota's latest processed games, newest first. guzz.in only lists wins. */
async function findGames() {
  const ids = [];
  for (let page = 0; page < PAGES; page++) {
    const rows = await openDota("parsedMatches" + (ids.length ? `?less_than_match_id=${ids.at(-1)}` : ""));
    if (!rows.length) break;
    ids.push(...rows.map((r) => Number(r.match_id)));
  }
  const sql = `select match_id, start_time, duration, radiant_win, avg_rank_tier, radiant_team from public_matches
    where game_mode = ${MIDWAY} and radiant_win = true and duration > 600 and match_id in (${ids.join(",")}) order by match_id desc`;
  const { rows } = await openDota("explorer?sql=" + encodeURIComponent(sql));
  return rows.map((r) => ({ id: r.match_id, start: r.start_time, duration: r.duration, won: r.radiant_win, rank: r.avg_rank_tier, heroes: r.radiant_team }));
}

/** Picks the games that help the heroes with the fewest saved games. */
function choose(found, saved, max) {
  const count = {};
  const add = (g) => g.heroes.forEach((h) => { const k = `${h} ${g.won}`; count[k] = (count[k] || 0) + 1; });
  saved.forEach(add);
  const left = found.filter((g) => !saved.some((s) => s.id === g.id)), picked = [];
  const need = (g) => g.heroes.reduce((sum, h) => sum + 1 / (1 + (count[`${h} ${g.won}`] || 0)), 0);
  while (left.length && picked.length < max) {
    const best = left.reduce((a, b) => (need(b) > need(a) ? b : a));
    left.splice(left.indexOf(best), 1);
    picked.push(best);
    add(best);
  }
  return picked;
}

async function readGame(game) {
  const { replay_url: url, players } = await openDota("matches/" + game.id);
  if (!REPLAY_URL.test(url || "")) throw new Error("no replay link");
  const dir = await mkdtemp(join(tmpdir(), "midway-"));
  try {
    const packed = join(dir, "packed"), demo = join(dir, "game.dem");
    const res = await fetch(url, { signal: AbortSignal.timeout(180000) });
    if (!res.ok) throw new Error(`the replay server answered ${res.status}`);
    await pipeline(Readable.fromWeb(res.body), createWriteStream(packed));
    // Valve names every replay .bz2, but newer ones are packed with zstd.
    const file = await open(packed);
    const { buffer } = await file.read(Buffer.alloc(4), 0, 4, 0);
    await file.close();
    const tool = buffer.toString("hex") === "28b52ffd" ? "zstd" : "bzip2";
    await run("sh", ["-c", `${tool} -dc "$1" > "$2"`, "sh", packed, demo]);
    const { stdout } = await run(READER, [demo], { maxBuffer: 1e7 });
    const result = JSON.parse(stdout);
    const heroes = (list) => list.join();
    if (!result || heroes(result.players.map((p) => p.hero)) !== heroes(players.map((p) => p.hero_id))) throw new Error("the replay's heroes don't match OpenDota's");
    return result;
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
}

/** Keeps a game while it's among the newest KEEP of its result for any of its heroes. */
function prune(games) {
  const count = {};
  return games.sort((a, b) => b.id - a.id).filter((g) => {
    const keys = g.heroes.map((h) => `${h} ${g.won}`), keep = keys.some((k) => (count[k] || 0) < KEEP);
    if (keep) keys.forEach((k) => (count[k] = (count[k] || 0) + 1));
    return keep;
  });
}

await mkdir(join(DATA, "games"), { recursive: true });
let saved = [];
try { saved = JSON.parse(await readFile(join(DATA, "index.json"), "utf8")).games; } catch (e) { if (e.code !== "ENOENT") throw e; }

let found = [];
try {
  found = await findGames();
} catch (e) {
  console.log(`::warning::No new games this time. ${e.message}`); // the saved ones stay, and the next run tries again
}
const picked = choose(found, saved, MAX_REPLAYS);
console.log(`${found.length} processed Midway wins found, ${saved.length} already saved, reading ${picked.length}`);

let failed = 0;
for (let i = 0; i < picked.length; i += 3) {
  await Promise.all(picked.slice(i, i + 3).map(async (game) => {
    try {
      await writeFile(join(DATA, "games", `${game.id}.json`), JSON.stringify(await readGame(game)));
      saved.push(game);
    } catch (e) {
      failed++;
      console.log(`${game.id} skipped: ${e.message}`);
    }
  }));
}

const games = prune(saved), ids = new Set(games.map((g) => `${g.id}.json`));
for (const file of await readdir(join(DATA, "games"))) if (!ids.has(file)) await rm(join(DATA, "games", file));
await writeFile(join(DATA, "index.json"), JSON.stringify({ updated: Math.floor(Date.now() / 1000), games }));
console.log(`saved ${picked.length - failed}, skipped ${failed}, ${games.length} games kept`);
if (picked.length && failed === picked.length) process.exitCode = 1; // so GitHub emails about it
