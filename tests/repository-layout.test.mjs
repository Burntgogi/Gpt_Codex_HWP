import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { access, readdir, readFile } from "node:fs/promises";
import { dirname, join, relative } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

import { isPrivateRepositoryPath } from "../scripts/public-content-policy.mjs";

const ROOT = dirname(fileURLToPath(new URL("../package.json", import.meta.url)));
const SOURCE = join(ROOT, "packages", "gpt-codex-hwp");
const RUNTIME = join(ROOT, "plugins", "gpt-codex-hwp");
const NPM_POLICY = Object.freeze({
  "ignore-scripts": "true",
  audit: "false",
  "package-lock": "true",
  "save-exact": "true",
  "engine-strict": "true",
});

test("public repository contains source and a separate compact runtime projection", async () => {
  for (const path of [
    "src/mcp.ts",
    "src/mcp-main.ts",
    "src/doctor-main.ts",
    "src/oneshot-main.ts",
    "src/runtime-bootstrap.ts",
    "tests/tools.test.ts",
    "scripts/hwpx-safe-edit/test_hwpx_safe_edit.py",
    "release-scripts/public-runtime-privacy.mjs",
    "vendor/kordoc-core/PROVENANCE.json",
    "skills/gpt-codex-hwp/SKILL.md",
  ]) await access(join(SOURCE, path));
  await access(join(ROOT, "plugins", "gpt-codex-hwp", "dist", "mcp.js"));
});

test("source package declares only approved direct dependencies", async () => {
  const sourcePackage = JSON.parse(await readFile(join(SOURCE, "package.json"), "utf8"));
  assert.deepEqual(Object.keys(sourcePackage.dependencies).sort(), [
    "@modelcontextprotocol/sdk",
    "@xmldom/xmldom",
    "cfb",
    "jszip",
    "kordoc",
    "markdown-it",
    "sharp",
    "zod",
  ]);
  assert.deepEqual(sourcePackage.optionalDependencies, { "@rhwp/core": "0.8.7" });
});

test("source lock contains no root-repository link from prefixed installs", async () => {
  const sourceLock = JSON.parse(await readFile(join(SOURCE, "package-lock.json"), "utf8"));
  const packageKeys = Object.keys(sourceLock.packages ?? {});

  assert.deepEqual(packageKeys.filter((path) => path === ".." || path.startsWith("../")), []);
  assert.doesNotMatch(JSON.stringify(sourceLock), /gpt-codex-hwp-repository|file:\.\.\/\.\./u);
  assert.equal(sourceLock.packages?.[""]?.dependencies?.kordoc, "file:vendor/kordoc-core");
  assert.equal(sourceLock.packages?.["node_modules/kordoc"]?.resolved, "vendor/kordoc-core");
});

test("public source contains no private planning or user-document paths", async () => {
  const files = await regularFiles(ROOT);
  const allowedFixture = "packages/gpt-codex-hwp/tests/fixtures/rhwp/re-01-hangul-only-hancom.hwp";
  const forbidden = files
    .map((path) => relative(ROOT, path).replaceAll("\\", "/"))
    .filter((path) => path !== allowedFixture)
    .filter((path) => /(^|\/)(docs\/superpowers|artifacts|tmp|node_modules)(\/|$)|\.(?:hwp|hwpx)$/iu.test(path));
  assert.deepEqual(forbidden, []);
});

test("public HEAD tracks no private planning, evidence, or user-document paths", () => {
  const result = spawnSync("git", ["ls-tree", "-rz", "--name-only", "HEAD"], {
    cwd: ROOT,
    encoding: "utf8",
  });
  assert.equal(result.status, 0, result.stderr || "git ls-tree failed");
  const forbidden = result.stdout.split("\0").filter(Boolean)
    .filter((path) => isPrivateRepositoryPath(path));
  assert.deepEqual(forbidden, []);
});

test("security boundary documentation repository exclusions cover private and generated files", () => {
  const ignored = [
    ".env",
    ".env.local",
    "secrets/private.pem",
    "secrets/private.key",
    "secrets/signing.p12",
    "secrets/signing.pfx",
    "secrets/certificate.cer",
    "secrets/certificate.crt",
    "credentials.json",
    "config/local.json",
    ".worktrees/security-review/file.txt",
    "coverage/lcov.info",
    "build/output.bin",
    "release-receipts/receipt.json",
    "benchmark-output/result.json",
    "release-staging/archive.zip",
    "package/__pycache__/cache.pyc",
    ".pytest_cache/state",
    ".venv/pyvenv.cfg",
    "node_modules/package/index.js",
    "private-document.hwp",
    "private-document.hwpx",
    ".claude/settings.local.json",
    ".vscode/settings.json",
    ".idea/workspace.xml",
    "npm-debug.log",
    "packages/gpt-codex-hwp/tsconfig.tsbuildinfo",
  ];

  for (const path of ignored) {
    assert.equal(isIgnored(path), true, `${path} must be ignored`);
  }
  assert.equal(isIgnored(".env.example"), false, ".env.example must remain publishable");
  assert.equal(
    isIgnored("packages/gpt-codex-hwp/tests/fixtures/rhwp/re-01-hangul-only-hancom.hwp"),
    false,
    "the pinned public fixture must remain publishable",
  );
});

test("security boundary documentation hook-free package installs use one effective npm policy", async () => {
  const roots = [ROOT, SOURCE, RUNTIME];
  const policies = await Promise.all(roots.map((root) => readFile(join(root, ".npmrc"), "utf8")));
  assert.equal(new Set(policies).size, 1, "root, source, and runtime .npmrc files must be byte-identical");

  for (const root of roots) {
    for (const [key, expected] of Object.entries(NPM_POLICY)) {
      assert.equal(effectiveNpmConfig(root, key), expected, `${relative(ROOT, root) || "."}: ${key}`);
    }
  }
});

function isIgnored(path) {
  const result = spawnSync("git", ["check-ignore", "--no-index", "--quiet", path], {
    cwd: ROOT,
    encoding: "utf8",
  });
  assert.ok([0, 1].includes(result.status), result.stderr || `git check-ignore failed for ${path}`);
  return result.status === 0;
}

function effectiveNpmConfig(root, key) {
  const windows = process.platform === "win32";
  const result = spawnSync(
    windows ? "cmd.exe" : "npm",
    windows
      ? ["/d", "/s", "/c", "npm.cmd", "config", "get", key]
      : ["config", "get", key],
    { cwd: root, encoding: "utf8" },
  );
  assert.equal(result.status, 0, result.stderr || `npm config get ${key} failed`);
  return result.stdout.trim();
}

async function regularFiles(root) {
  const output = [];
  for (const entry of await readdir(root, { withFileTypes: true })) {
    if ([".git", ".superpowers", "node_modules"].includes(entry.name)) continue;
    const path = join(root, entry.name);
    if (entry.isDirectory()) output.push(...await regularFiles(path));
    else if (entry.isFile()) output.push(path);
  }
  return output;
}

// Hosts cache installed plugins by version, so a content change that keeps the
// version can leave users on a stale copy. Changing korean-official-doc means
// bumping both of its manifests and recording the new content hash here.
const KOREAN_OFFICIAL_DOC_CONTENT_SHA256 = Object.freeze({
  "0.1.0": "2c227445094710507f153c1074ce69027a50c5e35341a2972f1aab65a5ca2028",
  "0.1.1": "4e81bca72155ecc53ca434b57f41202527dc7d74662ae6d3a72fb49681122e76",
});

test("korean-official-doc content is tied to its manifest version", async () => {
  const pluginRoot = join(ROOT, "plugins", "korean-official-doc");
  const manifests = [".codex-plugin/plugin.json", ".claude-plugin/plugin.json"];
  const versions = await Promise.all(manifests.map(async (path) =>
    JSON.parse(await readFile(join(pluginRoot, path), "utf8")).version));
  assert.equal(new Set(versions).size, 1, "both manifests carry the same version");
  const files = (await readdir(pluginRoot, { recursive: true, withFileTypes: true }))
    .filter((entry) => entry.isFile())
    .map((entry) => relative(pluginRoot, join(entry.parentPath, entry.name)).replaceAll("\\", "/"))
    .filter((path) => !manifests.includes(path))
    .sort();
  const hash = createHash("sha256");
  for (const path of files) {
    hash.update(`${path}\0`);
    hash.update(await readFile(join(pluginRoot, path)));
    hash.update("\0");
  }
  assert.equal(
    hash.digest("hex"),
    KOREAN_OFFICIAL_DOC_CONTENT_SHA256[versions[0]],
    "korean-official-doc changed: bump its version in both manifests and record the new hash",
  );
});
