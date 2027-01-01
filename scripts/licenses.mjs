// node scripts/licenses.mjs [rust target]
// Writes the licenses of every package built into the app to third-party-licenses/dependencies.txt,
// which goes into the installers.
import { execFileSync } from "node:child_process";
import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

const run = (command, args) =>
  // pnpm is a script on Windows, and those need a shell.
  execFileSync(command, args, { encoding: "utf8", maxBuffer: 2 ** 28, shell: command === "pnpm" && process.platform === "win32" });

function rustPackages(target) {
  const platform = target ? ["--filter-platform", target] : [];
  const { packages, resolve } = JSON.parse(run("cargo", ["metadata", "--locked", "--format-version", "1", ...platform]));
  const nodes = new Map(resolve.nodes.map((node) => [node.id, node]));
  const used = new Set();
  const visit = (id) => {
    if (used.has(id)) return;
    used.add(id);
    // Build and test tools are not part of the app.
    for (const { pkg, dep_kinds } of nodes.get(id).deps) if (dep_kinds.some(({ kind }) => kind === null)) visit(pkg);
  };
  visit(packages.find(({ name, source }) => name === "download-any-skill" && !source).id);
  return packages
    .filter(({ id, source }) => source && used.has(id))
    .map(({ name, version, license, manifest_path }) => ({ name, version, license, folder: dirname(manifest_path) }));
}

const npmPackages = () =>
  Object.values(JSON.parse(run("pnpm", ["licenses", "list", "--prod", "--json"])))
    .flat()
    .flatMap(({ name, versions, license, paths }) => paths.map((folder, i) => ({ name, version: versions[i] ?? versions[0], license, folder })));

const byText = new Map();
const withoutText = [];
for (const { name, version, license, folder } of [...rustPackages(process.argv[2]), ...npmPackages()]) {
  const label = `${name} ${version} (${license ?? "see its text"})`;
  const files = readdirSync(folder, { withFileTypes: true })
    .filter((file) => file.isFile() && /^(licen[cs]e|copying|notice|unlicense)/i.test(file.name))
    .map((file) => readFileSync(join(folder, file.name), "utf8").replace(/\r\n/g, "\n").trim());
  if (files.length === 0) withoutText.push(label);
  for (const text of new Set(files)) byText.set(text, [...(byText.get(text) ?? []), label]);
}

const line = "=".repeat(80);
const blocks = [...byText].map(([text, labels]) => `${line}\n${[...new Set(labels)].sort().join("\n")}\n${line}\n\n${text}\n`);
if (withoutText.length > 0) blocks.push(`${line}\nThese packages name a license but include no text of it\n${line}\n\n${withoutText.sort().join("\n")}\n`);
writeFileSync(new URL("../third-party-licenses/dependencies.txt", import.meta.url), blocks.join("\n"));
console.log(`${byText.size} license texts, ${withoutText.length} packages without one`);
