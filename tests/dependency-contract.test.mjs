import assert from "node:assert/strict";
import { cp, mkdtemp, mkdir, readFile, readdir, rm, symlink, unlink, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

import {
  EXCLUDED_PACKAGES,
  assertCompactLockfile,
} from "../packages/gpt-codex-hwp/release-scripts/compact-policy.mjs";
import {
  INSTALLED_EXCLUDED_PACKAGES,
  assertInstalledDependencyTree,
  isInstalledExcludedPackagePath,
  verifyInstalledDependencies,
} from "../scripts/verify-installed-dependencies.mjs";
import { createCanonicalTemporaryDirectory } from "../scripts/canonical-temp.mjs";

const ROOT = dirname(fileURLToPath(new URL("../package.json", import.meta.url)));
const SOURCE = join(ROOT, "packages", "gpt-codex-hwp");
const RUNTIME = join(ROOT, "plugins", "gpt-codex-hwp");
const LOCAL_KORDOC_SPECIFIER = "file:vendor/kordoc-core";
const LOCAL_KORDOC_RESOLUTION = "vendor/kordoc-core";
const EXPECTED_EXCLUDED_PACKAGES = Object.freeze([
  "@huggingface/transformers",
  "onnxruntime-node",
  "onnxruntime-web",
  "@hyzyla/pdfium",
  "pdfjs-dist",
  "boolean",
]);
const EXPECTED_TOOL_NAMES = Object.freeze([
  "hwp_create_svg_asset",
  "hwp_detect_format",
  "hwp_fill_form",
  "hwp_generate_hwpx",
  "hwp_insert_image",
  "hwp_patch_document",
  "hwp_read",
  "hwp_render_preview",
  "hwp_validate",
]);

test("dependency contract resolves the patched Hono Node adapter in both locks", async () => {
  for (const [label, root] of [["source", SOURCE], ["runtime", RUNTIME]]) {
    const lock = await readJson(join(root, "package-lock.json"));
    const adapter = lock.packages?.["node_modules/@hono/node-server"];
    assert.equal(adapter?.version, "2.1.6", label);
    assert.equal(
      adapter?.resolved,
      "https://registry.npmjs.org/@hono/node-server/-/node-server-2.1.6.tgz",
      label,
    );
  }
});

test("dependency contract resolves patched production dependencies and projects an equivalent graph", async () => {
  const locks = new Map();
  for (const [label, root] of [["source", SOURCE], ["runtime", RUNTIME]]) {
    const lock = await readJson(join(root, "package-lock.json"));
    locks.set(label, lock);
    assert.deepEqual(
      Object.entries(lock.packages)
        .filter(([path]) => path.endsWith("/node_modules/zod") || path === "node_modules/zod")
        .map(([, record]) => record.version),
      ["4.6.7"],
      label,
    );
    assert.equal(lock.packages?.["node_modules/body-parser"]?.version, "2.4.0", label);
    assert.equal(lock.packages?.["node_modules/@xmldom/xmldom"]?.version, "0.9.12", label);
    assert.equal(lock.packages?.["node_modules/sharp"]?.version, "0.35.5", label);
    assert.equal(lock.packages?.["node_modules/fast-uri"]?.version, "3.1.9", label);
    assert.equal(lock.packages?.["node_modules/hono"]?.version, "4.13.16", label);
    assert.equal(lock.packages?.["node_modules/qs"]?.version, "6.17.1", label);
    assert.equal(lock.packages?.["node_modules/ip-address"]?.version, "10.7.5", label);
    assert.equal(lock.packages?.["node_modules/cross-spawn"]?.version, "7.1.2", label);
  }

  assert.deepEqual(
    productionDependencyGraph(locks.get("runtime")),
    productionDependencyGraph(locks.get("source")),
  );
  assert.equal(
    Object.hasOwn(locks.get("source").packages["node_modules/@img/sharp-wasm32"], "cpu"),
    false,
  );
  assert.deepEqual(
    locks.get("runtime").packages["node_modules/@img/sharp-wasm32"].cpu,
    ["wasm32"],
  );
  for (const path of ["node_modules/@emnapi/runtime", "node_modules/tslib"]) {
    assert.equal(Object.hasOwn(locks.get("runtime").packages[path], "cpu"), false, path);
  }
});

test("installed Zod rejects an oversized array before reading any elements", () => {
  const requireSource = createRequire(join(SOURCE, "package.json"));
  const { z } = requireSource("zod");
  const input = Array(10_001);
  Object.defineProperty(input, 0, {
    get() { assert.fail("An oversized array must be rejected before element validation."); },
  });
  const result = z.array(z.string()).max(10_000).safeParse(input);
  assert.equal(result.success, false);
  assert.deepEqual(result.error.issues.map((issue) => issue.code), ["too_big"]);
});

test("installed URI normalization folds percent-encoded uppercase hosts", () => {
  const requireSource = createRequire(join(SOURCE, "package.json"));
  const uri = requireSource("fast-uri");
  for (const reference of ["//%41.com", "//A.com", "//a.com"]) {
    assert.equal(uri.parse(reference).host, "a.com");
    assert.equal(uri.normalize(reference), "//a.com");
    assert.equal(uri.equal(reference, "//a.com"), true);
  }
});

test("public installation guidance uses the explicit durable-runtime installer and no normalizer", async () => {
  for (const path of [
    join(ROOT, "README.md"),
    join(ROOT, "README.en.md"),
    join(SOURCE, "skills", "gpt-codex-hwp", "SKILL.md"),
  ]) {
    const content = await readFile(path, "utf8");
    assert.doesNotMatch(content, /normalize-sharp-optional-tree|normaliz(?:e|ation).*Sharp/iu, path);
    assert.match(content, /node dist\/install-runtime\.js --json/u, path);
    assert.match(content, /RUNTIME_INSTALL_OK/u, path);
    assert.match(content, /RUNTIME_NOT_INSTALLED/u, path);
  }
  const skill = await readFile(join(SOURCE, "skills", "gpt-codex-hwp", "SKILL.md"), "utf8");
  assert.doesNotMatch(skill, /npm ci --omit=dev --ignore-scripts/u);
});

test("public guidance makes one-shot execution the default lifecycle", async () => {
  const skill = await readFile(join(SOURCE, "skills", "gpt-codex-hwp", "SKILL.md"), "utf8");
  assert.match(skill, /dist\/oneshot\.js/u);
  assert.match(skill, /--request/u);
  assert.match(skill, /--response/u);
  assert.match(skill, /two parent directories|두 단계 상위/iu);
  assert.match(skill, /exactly the keys\s+"schemaVersion",\s+"tool",\s+and\s+"arguments"/iu);
  assert.match(skill, /\{plugin_root\}\/examples\/oneshot-tool-schemas\.json/u);
  assert.match(skill, /\{"schemaVersion":1,"tool":"hwp_detect_format","arguments":\{"file_path":"C:\\\\Documents\\\\sample\.hwp"\}\}/u);
  assert.match(skill, /owner-only control directory/iu);
  assert.match(skill, /0700.*0600/iu);
  assert.match(skill, /current user plus SYSTEM/iu);
  assert.match(skill, /exact request, response, and empty directory/iu);

  const korean = await readFile(join(ROOT, "README.md"), "utf8");
  const english = await readFile(join(ROOT, "README.en.md"), "utf8");
  for (const content of [korean, english]) {
    assert.match(content, /dist\/oneshot\.js/u);
    assert.match(content, /examples\/mcp-manual\.json/u);
    assert.match(content, /\/mcp/u);
  }
  assert.match(korean, /상주.*Node|Node.*상주/u);
  assert.match(english, /persistent.*Node|Node.*persistent/iu);
});

test("dependency contract resolves Kordoc only through the vendored compact core", async () => {
  const sourcePackage = await readJson(join(SOURCE, "package.json"));
  const sourceLock = await readJson(join(SOURCE, "package-lock.json"));
  const runtimePackage = await readJson(join(RUNTIME, "package.json"));
  const runtimeLock = await readJson(join(RUNTIME, "package-lock.json"));

  for (const [label, packageJson, lock] of [
    ["source", sourcePackage, sourceLock], ["runtime", runtimePackage, runtimeLock],
  ]) {
    assert.equal(packageJson.dependencies?.kordoc, LOCAL_KORDOC_SPECIFIER, label);
    assert.equal(lock.packages?.[""]?.dependencies?.kordoc, LOCAL_KORDOC_SPECIFIER, label);
  }
  assert.deepEqual(
    sourceLock.packages?.["node_modules/kordoc"],
    { resolved: LOCAL_KORDOC_RESOLUTION, link: true },
  );
  assert.equal(sourceLock.packages?.["vendor/kordoc-core"]?.version, "3.18.1");
  assert.equal(sourceLock.packages?.["vendor/kordoc-core"]?.license, "MIT");
  assert.equal(runtimeLock.packages?.["node_modules/kordoc"]?.version, "3.18.1");
  assert.equal(runtimeLock.packages?.["node_modules/kordoc"]?.resolved, LOCAL_KORDOC_SPECIFIER);
  assert.equal(runtimeLock.packages?.["node_modules/kordoc"]?.license, "MIT");
  assert.equal(Object.hasOwn(runtimeLock.packages, "vendor/kordoc-core"), false);
});

test("dependency contract independently pins every heavyweight exclusion", async () => {
  assert.deepEqual(EXCLUDED_PACKAGES, EXPECTED_EXCLUDED_PACKAGES);
  assert.deepEqual(INSTALLED_EXCLUDED_PACKAGES, EXPECTED_EXCLUDED_PACKAGES);
  for (const packageName of EXPECTED_EXCLUDED_PACKAGES) {
    assert.equal(isInstalledExcludedPackagePath(`node_modules/${packageName}/package.json`), true, packageName);
    assert.equal(
      isInstalledExcludedPackagePath(`node_modules/transitive/node_modules/${packageName}/package.json`),
      true,
      packageName,
    );
  }
});

test("dependency contract excludes heavyweight packages from both locks", async () => {
  for (const [label, root] of [["source", SOURCE], ["runtime", RUNTIME]]) {
    const lock = await readJson(join(root, "package-lock.json"));
    assert.deepEqual(assertCompactLockfile(lock), [], label);
    const excludedPaths = Object.keys(lock.packages ?? {}).filter(isInstalledExcludedPackagePath);
    assert.deepEqual(excludedPaths, [], label);
  }
});

test("dependency contract keeps exactly nine public runtime tools", async () => {
  const toolRoot = join(RUNTIME, "dist", "tools");
  const names = new Set();
  for (const entry of await readdir(toolRoot, { withFileTypes: true })) {
    if (!entry.isFile() || !entry.name.endsWith(".js")) continue;
    const source = await readFile(join(toolRoot, entry.name), "utf8");
    for (const match of source.matchAll(/(?:export\s+)?const\s+HWP_[A-Z0-9_]+_TOOL_NAME\s*=\s*"(hwp_[a-z0-9_]+)"/gu)) {
      names.add(match[1]);
    }
  }
  assert.deepEqual([...names].sort(comparePaths), [...EXPECTED_TOOL_NAMES]);
});

test("installed dependency verifier accepts only the canonical Kordoc link", async (t) => {
  const root = await mkdtemp(join(tmpdir(), "gpt-codex-hwp-dependency-contract-"));
  t.after(async () => rm(root, { recursive: true, force: true, maxRetries: 5 }));
  const nodeModules = join(root, "node_modules");
  const vendor = join(root, "vendor", "kordoc-core");
  await mkdir(nodeModules, { recursive: true });
  await mkdir(vendor, { recursive: true });
  await writeFile(join(vendor, "package.json"), "{}\n");
  try {
    await symlink(vendor, join(nodeModules, "kordoc"), process.platform === "win32" ? "junction" : "dir");
  } catch (error) {
    if (["EPERM", "EACCES", "ENOTSUP"].includes(error?.code ?? "")) {
      t.skip(`directory-link capability is unavailable: ${error.code}`);
      return;
    }
    throw error;
  }

  await assert.doesNotReject(assertInstalledDependencyTree({ packageRoot: root, label: "fixture" }));

  await mkdir(join(nodeModules, "onnxruntime-node"));
  await assert.rejects(
    assertInstalledDependencyTree({ packageRoot: root, label: "fixture" }),
    /excluded package path.*node_modules\/onnxruntime-node/iu,
  );
  await rm(join(nodeModules, "onnxruntime-node"), { recursive: true });

  await unlink(join(nodeModules, "kordoc"));
  const wrongTarget = join(root, "wrong-kordoc");
  await mkdir(wrongTarget);
  await symlink(wrongTarget, join(nodeModules, "kordoc"), process.platform === "win32" ? "junction" : "dir");
  await assert.rejects(
    assertInstalledDependencyTree({ packageRoot: root, label: "fixture" }),
    /Kordoc link target is not the vendored compact core/iu,
  );
});

test("installed dependency verifier accepts only an exact durable-runtime Kordoc copy", async (t) => {
  const root = await createCanonicalTemporaryDirectory({ prefix: "gpt-codex-hwp-copied-kordoc-" });
  t.after(async () => rm(root, { recursive: true, force: true, maxRetries: 5 }));
  const vendor = join(root, "vendor", "kordoc-core");
  const installed = join(root, "node_modules", "kordoc");
  await cp(join(SOURCE, "vendor", "kordoc-core"), vendor, { recursive: true });
  await cp(vendor, installed, { recursive: true });
  await rm(join(installed, "PROVENANCE.json"));

  await assert.doesNotReject(assertInstalledDependencyTree({
    packageRoot: root,
    label: "durable runtime",
    allowCopiedKordoc: true,
  }));
  await writeFile(join(installed, "dist", "index.js"), "tampered\n");
  await assert.rejects(
    assertInstalledDependencyTree({
      packageRoot: root,
      label: "durable runtime",
      allowCopiedKordoc: true,
    }),
    /copied Kordoc does not match the vendored compact core/iu,
  );
});

test("source-only dependency verification needs no installed runtime and rejects bad source trees", async (t) => {
  const root = await mkdtemp(join(tmpdir(), "gpt-codex-hwp-source-dependencies-"));
  t.after(async () => rm(root, { recursive: true, force: true, maxRetries: 5 }));
  const source = join(root, "packages", "gpt-codex-hwp");
  const nodeModules = join(source, "node_modules");
  const vendor = join(source, "vendor", "kordoc-core");
  await mkdir(nodeModules, { recursive: true });
  await mkdir(vendor, { recursive: true });
  await writeFile(join(vendor, "package.json"), "{}\n");
  try {
    await symlink(vendor, join(nodeModules, "kordoc"), process.platform === "win32" ? "junction" : "dir");
  } catch (error) {
    if (["EPERM", "EACCES", "ENOTSUP"].includes(error?.code ?? "")) {
      t.skip(`directory-link capability is unavailable: ${error.code}`);
      return;
    }
    throw error;
  }

  const sourceOnly = await verifyInstalledDependencies({ root, sourceOnly: true });
  assert.deepEqual(Object.keys(sourceOnly), ["source"]);
  assert.equal(sourceOnly.source.label, "source");
  await assert.rejects(
    verifyInstalledDependencies({ root }),
    /runtime node_modules is missing/iu,
  );

  await mkdir(join(nodeModules, "boolean"));
  await assert.rejects(
    verifyInstalledDependencies({ root, sourceOnly: true }),
    /source contains excluded package path.*node_modules\/boolean/iu,
  );
  await rm(join(nodeModules, "boolean"), { recursive: true });
  await rm(nodeModules, { recursive: true });
  await assert.rejects(
    verifyInstalledDependencies({ root, sourceOnly: true }),
    /source node_modules is missing/iu,
  );
});

async function readJson(path) {
  return JSON.parse(await readFile(path, "utf8"));
}

function comparePaths(left, right) {
  return left.localeCompare(right, "en");
}

function productionDependencyGraph(lock) {
  return Object.entries(lock.packages ?? {})
    .filter(([path, record]) => path !== "" && path !== LOCAL_KORDOC_RESOLUTION && record?.dev !== true)
    .map(([path, link]) => {
      const record = link?.link === true ? lock.packages?.[link.resolved] : link;
      return {
        name: record?.name ?? packageNameFromLockPath(path),
        version: record?.version ?? null,
        integrity: record?.integrity ?? null,
      };
    })
    .sort((left, right) => JSON.stringify(left).localeCompare(JSON.stringify(right), "en"));
}

function packageNameFromLockPath(path) {
  const segments = path.split("/");
  const packageStart = segments.lastIndexOf("node_modules") + 1;
  if (segments[packageStart]?.startsWith("@")) return `${segments[packageStart]}/${segments[packageStart + 1]}`;
  return segments[packageStart] ?? path;
}
