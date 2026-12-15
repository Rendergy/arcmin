// Prepares a release from the built files: gives the downloads lasting names, and writes the
// release page text and latest.json (what installed copies of Arcmin read to find an update).
// Usage: node scripts/release.mjs <folder with the built files> <folder to write to>
import { copyFileSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const [from, to] = process.argv.slice(2);
const version = JSON.parse(readFileSync("src-tauri/tauri.conf.json", "utf8")).version;
const cargo = readFileSync("src-tauri/Cargo.toml", "utf8").match(/^version = "(.+)"/m)[1];
if (cargo !== version) throw new Error(`Cargo.toml says ${cargo} but tauri.conf.json says ${version}`);

const changes = readFileSync("CHANGELOG.md", "utf8").replace(/\r\n/g, "\n").split(/^## /m);
const section = changes.find((s) => s.startsWith(`${version}\n`));
if (!section) throw new Error(`CHANGELOG.md has no section for ${version}`);
const notes = section.slice(version.length).trim();

const files = readdirSync(from, { recursive: true }).map(String);
const one = (ending) => {
  const found = files.filter((f) => f.endsWith(ending));
  if (found.length !== 1) throw new Error(`Expected one ${ending}, found ${found.length}`);
  return join(from, found[0]);
};
mkdirSync(to, { recursive: true });
const take = (ending, name) => copyFileSync(one(ending), join(to, name));
take("-setup.exe", "Arcmin-Windows-setup.exe");
take(".dmg", "Arcmin-Mac.dmg");
take(".app.tar.gz", "Arcmin-Mac-update.tar.gz");

const base = `https://github.com/Rendergy/arcmin/releases/download/v${version}`;
const signed = (ending, name) => ({ signature: readFileSync(one(`${ending}.sig`), "utf8").trim(), url: `${base}/${name}` });
const windows = signed("-setup.exe", "Arcmin-Windows-setup.exe");
const mac = signed(".app.tar.gz", "Arcmin-Mac-update.tar.gz");
const platforms = { "windows-x86_64": windows, "darwin-aarch64": mac, "darwin-x86_64": mac };
writeFileSync(join(to, "latest.json"), JSON.stringify({ version, notes, pub_date: new Date().toISOString(), platforms }, null, 2));

writeFileSync(
  "release-page.md",
  `## Download

- **Windows:** [Arcmin-Windows-setup.exe](${base}/Arcmin-Windows-setup.exe)
- **Mac** (macOS 13 or newer): [Arcmin-Mac.dmg](${base}/Arcmin-Mac.dmg)

You'll need a paid Claude plan (Pro or higher). You can ignore the other files in the list below.

## What's new

${notes}

## If your computer shows a warning

You may see a warning the first time you open Arcmin. That's because Arcmin is new and isn't signed with a paid Microsoft or Apple certificate yet, so your computer doesn't recognize who made it. It doesn't mean a virus was found.

- **Windows:** click **More info**, then **Run anyway**.
- **Mac:** click **Done** (don't move it to the Trash). Open **System Settings**, then **Privacy & Security**, scroll down and click **Open Anyway**.

Only do this for a copy of Arcmin you downloaded from this project. If a warning says it found a virus or malware, don't open the file, and please [tell us](https://github.com/Rendergy/arcmin/issues).
`,
);
console.log(`Arcmin ${version} is ready`);
