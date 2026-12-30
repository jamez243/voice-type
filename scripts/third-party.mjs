// Writes THIRD-PARTY-NOTICES.md: every library inside VoiceType.exe, its
// licence, where its source is, and the licence texts it ships with.
// Run "npm ci" and one cargo build first. It downloads nothing.
import { execFileSync } from "node:child_process";
import { existsSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

const target = "x86_64-pc-windows-msvc";
const cargo = (...args) =>
  execFileSync("cargo", [...args, "--offline", "--locked", "--manifest-path", "src-tauri/Cargo.toml"], {
    encoding: "utf8",
    maxBuffer: 1 << 28,
    stdio: ["ignore", "pipe", "ignore"],
  });

const shipped = new Set(
  cargo("tree", "--target", target, "-e", "normal,no-proc-macro", "--prefix", "none", "--format", "{p}")
    .split("\n")
    .map((line) => line.match(/^(\S+) v(\S+)/))
    .filter(Boolean)
    .map(([, name, version]) => `${name} ${version}`),
);
const packages = JSON.parse(cargo("metadata", "--format-version", "1", "--filter-platform", target))
  .packages.filter((item) => item.source && shipped.has(`${item.name} ${item.version}`))
  .map((item) => ({
    name: item.name,
    version: item.version,
    license: item.license ?? "see its licence file",
    url: `https://crates.io/crates/${item.name}/${item.version}`,
    dir: dirname(item.manifest_path),
  }));
const api = JSON.parse(readFileSync("node_modules/@tauri-apps/api/package.json", "utf8"));
packages.push({
  name: api.name,
  version: api.version,
  license: api.license,
  url: `https://www.npmjs.com/package/${api.name}/v/${api.version}`,
  dir: "node_modules/@tauri-apps/api",
});
packages.push({
  name: "ai-providers",
  version: "1.0.0",
  license: "MIT",
  url: "https://github.com/jamez243/scratchme",
  dir: "src-tauri/ai",
});
packages.sort((a, b) => a.name.localeCompare(b.name) || a.version.localeCompare(b.version));

// Many libraries carry the same text, so each text appears once with its users.
const texts = new Map();
const without = [];
for (const item of packages) {
  const files = existsSync(item.dir)
    ? readdirSync(item.dir).filter((name) => /^(licen[cs]e|copying|notice|copyright|unlicense)/i.test(name))
    : [];
  let found = false;
  for (const name of files.sort()) {
    let text;
    try {
      text = readFileSync(join(item.dir, name), "utf8").replace(/\r/g, "").trim();
    } catch {
      continue; // a folder of licences
    }
    found = true;
    if (!texts.has(text)) texts.set(text, []);
    texts.get(text).push(`${item.name} ${item.version}`);
  }
  if (!found) without.push(`${item.name} ${item.version} (${item.license})`);
}

const out = [
  "# Third-party notices",
  "",
  "Voice Type is under the MIT licence in LICENSE. Its program file contains the libraries below, each under its own licence.",
  "The libraries under MPL-2.0 are used unchanged; their source is at the link beside each one.",
  "Its list of AI providers, src-tauri/ai, comes from Mrkdwn (https://github.com/jamez243/scratchme), also under the MIT licence, with two small additions.",
  "Voice Type contains no speech or language model.",
  "",
  "| Library | Version | Licence | Source |",
  "|---|---|---|---|",
  ...packages.map((item) => `| ${item.name} | ${item.version} | ${item.license} | ${item.url} |`),
  "",
];
if (without.length) {
  out.push("These packages name their licence but include no licence file:", "", ...without.map((item) => `- ${item}`), "");
}
out.push("## Licence texts", "");
for (const [text, users] of texts) {
  const longest = Math.max(3, ...[...text.matchAll(/`+/g)].map((match) => match[0].length + 1));
  const fence = "`".repeat(longest);
  out.push(`Used by: ${users.join(", ")}`, "", `${fence}text`, text, fence, "");
}
writeFileSync("THIRD-PARTY-NOTICES.md", out.join("\n"));
console.log(`${packages.length} libraries, ${texts.size} licence texts, ${without.length} without a file`);