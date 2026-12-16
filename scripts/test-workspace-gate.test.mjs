import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { resolveReleaseArtifactGraph } from "./resolve-release-artifact-graph.mjs";

const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const rootPackage = packageJson("package.json");
const maintainedWorkspaceNames = [
  "@openaide/app-server-client",
  "@openaide/app-shell-contracts",
  "openaide-desktop",
  "openaide-frontend",
  "openaide-vscode-extension",
  "openaide-web",
];

test("default npm test runs the backend and every maintained workspace exactly once", () => {
  const rootTest = rootPackage.scripts.test;
  assert.equal(occurrences(rootTest, "npm run backend:test"), 1);
  assert.equal(occurrences(rootTest, "npm run build:typescript-deps"), 1);
  assert.equal(occurrences(rootTest, "npm run test --workspaces --if-present"), 1);
  assert.doesNotMatch(rootTest, /--workspace(?:=|\s)/);

  const workspacePackages = rootPackage.workspaces.map((workspace) => packageJson(`${workspace}/package.json`));
  assert.deepEqual(
    workspacePackages.map((workspace) => workspace.name).sort(),
    maintainedWorkspaceNames.toSorted(),
  );
  for (const workspace of workspacePackages) {
    assert.ok(workspace.scripts?.test, `${workspace.name} must define a test script`);
  }
});

test("default gate runs maintained repository integration tests", () => {
  const gate = rootPackage.scripts["test:gate"];
  for (const testFile of [
    "deploy/local-web.test.mjs",
    "scripts/check-release-main-ci.test.mjs",
    "scripts/local-web.test.mjs",
    "scripts/reconcile-release-registry.test.mjs",
    "scripts/redeploy-web-dev.test.mjs",
    "scripts/release-version.test.mjs",
    "scripts/retry-release.test.mjs",
    "scripts/smoke-release-vsix.test.mjs",
    "scripts/validate-release-notes.test.mjs",
  ]) {
    assert.match(gate, new RegExp(testFile.replaceAll(".", "\\.")));
  }
});

test("default npm check includes every workspace that exposes a check script", () => {
  const rootCheck = rootPackage.scripts.check;
  assert.equal(occurrences(rootCheck, "npm run build:typescript-deps"), 1);
  assert.equal(occurrences(rootCheck, "npm run check --workspaces --if-present"), 1);

  const workspacePackages = rootPackage.workspaces.map((workspace) => packageJson(`${workspace}/package.json`));
  const checkedWorkspaceNames = workspacePackages
    .filter((workspace) => workspace.scripts?.check)
    .map((workspace) => workspace.name)
    .sort();
  assert.deepEqual(checkedWorkspaceNames, [
    "@openaide/app-server-client",
    "@openaide/app-shell-contracts",
    "openaide-desktop",
    "openaide-frontend",
    "openaide-vscode-extension",
  ]);
});

test("the local CI command runs every required validation class", () => {
  const ci = rootPackage.scripts.ci;
  assert.match(ci, /cargo fmt --all --check/);
  assert.match(ci, /cargo clippy --workspace --all-targets -- -D warnings/);
  assert.match(ci, /npm run check/);
  assert.match(ci, /npm run test/);
  assert.match(ci, /npm run build/);
});

test("workflows pin every external action and declared release toolchain", () => {
  const workflowDirectory = path.join(repoRoot, ".github", "workflows");
  for (const workflowName of [
    "../actions/release-rust/action.yml",
    "../actions/package-desktop/action.yml",
    "../actions/package-vsix/action.yml",
    "android.yml",
    "build-app-server-target.yml",
    "build-relay.yml",
    "build-vsix.yml",
    "ci.yml",
    "package-desktop-target.yml",
    "package-vsix-target.yml",
    "reconcile-release.yml",
    "release.yml",
    "retry-release.yml",
    "version-bump.yml",
    "warm-release-caches.yml",
  ]) {
    const workflow = readFileSync(path.join(workflowDirectory, workflowName), "utf8");
    for (const match of workflow.matchAll(/^\s*-?\s*uses:\s+([^\s#]+)/gm)) {
      if (!match[1].startsWith("./")) {
        assert.match(match[1], /@[0-9a-f]{40}$/, `${workflowName} must pin ${match[1]} to a commit`);
      }
    }
  }

  assert.equal(readFileSync(path.join(repoRoot, ".node-version"), "utf8").trim(), "24.18.0");
  assert.match(readFileSync(path.join(repoRoot, "rust-toolchain.toml"), "utf8"), /channel = "1\.97\.1"/);
  assert.match(rootPackage.devDependencies["@vscode/vsce"], /^\d+\.\d+\.\d+$/);
  assert.equal(rootPackage.devDependencies.ovsx, "1.4.0");
});

test("the root package is the only source of the release version", () => {
  assert.notEqual(rootPackage.version, "0.0.0");

  for (const workspacePath of rootPackage.workspaces) {
    const workspace = packageJson(`${workspacePath}/package.json`);
    assert.equal(workspace.version, "0.0.0", `${workspace.name} must not duplicate the release version`);

    for (const dependencies of [workspace.dependencies, workspace.devDependencies]) {
      for (const [name, version] of Object.entries(dependencies ?? {})) {
        if (name.startsWith("@openaide/")) {
          assert.equal(version, "*", `${workspace.name} must link local workspace ${name} without a release pin`);
        }
      }
    }
  }

  for (const relativePath of [
    "openaide-rs/app-server/Cargo.toml",
    "openaide-rs/app-server-protocol/Cargo.toml",
  ]) {
    const manifest = readFileSync(path.join(repoRoot, relativePath), "utf8");
    assert.match(manifest, /^version = "0\.0\.0"$/m, `${relativePath} must not duplicate the release version`);
  }
});

test("a manual workflow commits and tags an exact release version", () => {
  const versionBump = readFileSync(path.join(repoRoot, ".github/workflows/version-bump.yml"), "utf8");

  assert.match(versionBump, /workflow_dispatch:/);
  assert.match(versionBump, /version:/);
  assert.match(versionBump, /type: string/);
  assert.match(versionBump, /release_notes:[\s\S]*required for a stable release[\s\S]*required: false/);
  assert.match(versionBump, /concurrency:[\s\S]*cancel-in-progress: false/);
  assert.match(versionBump, /actions\/create-github-app-token@[0-9a-f]{40}/);
  assert.match(versionBump, /client-id: \$\{\{ secrets\.RELEASE_APP_CLIENT_ID \}\}/);
  assert.match(versionBump, /RELEASE_APP_PRIVATE_KEY/);
  assert.match(versionBump, /npm version "\$RELEASE_VERSION".*--no-git-tag-version/);
  assert.match(versionBump, /git commit --file "\$notes_path"/);
  assert.match(versionBump, /git tag --annotate "v\$RELEASE_VERSION"/);
  assert.match(versionBump, /node scripts\/check-release-main-ci\.mjs/);
  assert.match(versionBump, /node scripts\/release-version\.mjs next "\$RELEASE_VERSION"/);
  assert.match(versionBump, /RELEASE_NOTES: \$\{\{ inputs\.release_notes \}\}/);
  assert.match(versionBump, /printf '%s\\n' "\$RELEASE_NOTES" > "\$notes_path"/);
  assert.match(versionBump, /node scripts\/validate-release-notes\.mjs/);
  // Written notes, and every stable release, are validated before GitHub may list a prerelease's pull requests.
  assert.match(
    versionBump,
    /-n "\$\{RELEASE_NOTES\/\/\[\[:space:\]\]\/\}" \|\| "\$RELEASE_VERSION" != \*-\*[\s\S]*validate-release-notes\.mjs[\s\S]*exit 0[\s\S]*releases\/generate-notes/,
  );
  assert.doesNotMatch(versionBump, /cp release-notes\.md|git diff --quiet .*release-notes\.md/);
  assert.match(versionBump, /node scripts\/update-extension-changelog\.mjs "\$RELEASE_VERSION" "\$notes_path"/);
  assert.match(versionBump, /git add package\.json package-lock\.json apps\/vscode-extension\/CHANGELOG\.md/);
  assert.match(versionBump, /git push --atomic origin "HEAD:refs\/heads\/main" "refs\/tags\/v\$RELEASE_VERSION"/);
  assert.doesNotMatch(versionBump, /--follow-tags/);
  assert.doesNotMatch(versionBump, /inputs\.bump|options:\s*\n\s*- patch/);
});

test("a prerelease leaves the deployed stable Windows update feed in place", () => {
  const release = readFileSync(path.join(repoRoot, ".github/workflows/release.yml"), "utf8");
  const job = release.slice(release.indexOf("  desktop-update-feed:"), release.indexOf("  marketplace:"));

  assert.match(job, /actions\/deploy-pages@/);
  assert.match(job, /^ {4}if: \$\{\{ !contains\(github\.ref_name, '-'\) \}\}$/m);
});

test("a release builds Android as soon as the Linux App Server it pins exists", () => {
  const release = readFileSync(path.join(repoRoot, ".github/workflows/release.yml"), "utf8");
  const artifactBuild = readFileSync(path.join(repoRoot, ".github/workflows/build-vsix.yml"), "utf8");
  const job = artifactBuild.slice(artifactBuild.indexOf("\n  android-release:"), artifactBuild.indexOf("\n  android:\n"));

  assert.match(release, /android_release: true/);
  assert.doesNotMatch(release, /uses: \.\/\.github\/workflows\/android\.yml/);
  assert.match(job, /needs: \[prepare, server-linux-x64-musl\]/);
  assert.match(job, /release: true/);
});

test("release publishing produces every supported VSIX and desktop package", () => {
  const release = readFileSync(path.join(repoRoot, ".github/workflows/release.yml"), "utf8");
  const artifactBuild = readFileSync(path.join(repoRoot, ".github/workflows/build-vsix.yml"), "utf8");
  const serverBuild = readFileSync(path.join(repoRoot, ".github/workflows/build-app-server-target.yml"), "utf8");
  const vsixBuild = readFileSync(path.join(repoRoot, ".github/actions/package-vsix/action.yml"), "utf8");
  const desktopBuild = readFileSync(path.join(repoRoot, ".github/actions/package-desktop/action.yml"), "utf8");
  const extensionPackage = packageJson("apps/vscode-extension/package.json");

  assert.match(release, /uses: \.\/\.github\/workflows\/build-vsix\.yml/);
  assert.match(release, /artifacts: all/);
  assert.match(release, /version: \$\{\{ needs\.validate\.outputs\.version \}\}/);
  assert.match(vsixBuild, /cp LICENSE apps\/vscode-extension\/LICENSE/);
  assert.match(vsixBuild, /cd apps\/vscode-extension/);
  assert.match(vsixBuild, /npm exec -- vsce package/);
  assert.match(vsixBuild, /--no-dependencies/);
  assert.equal(occurrences(serverBuild, "cargo build --locked --release -p openaide-app-server"), 2);
  assert.match(serverBuild, /name: app-server-\$\{\{ inputs\.target \}\}/);
  assert.match(vsixBuild, /actions\/download-artifact@[0-9a-f]{40}/);
  assert.match(vsixBuild, /node scripts\/smoke-release-vsix\.mjs/);
  assert.match(vsixBuild, /app-server-linux-x64-musl/);
  assert.match(desktopBuild, /--bundles "\$\{\{ steps\.target\.outputs\.bundle \}\}"/);
  assert.match(desktopBuild, /tauri\.release-bundle\.conf\.json/);
  assert.match(desktopBuild, /openaide-app-server-\$\{\{ steps\.target\.outputs\.target_triple \}\}/);
  assert.match(release, /openaide-desktop-windows-x64-\$RELEASE_VERSION\.exe/);
  assert.match(release, /openaide-desktop-macos-arm64-\$RELEASE_VERSION\.dmg/);
  assert.match(release, /name: app-server-linux-x64-musl\n/);
  assert.match(release, /pattern: vscode-\*\n/);
  assert.match(release, /name: android\n/);
  assert.match(release, /name: app-server-android-arm64\n/);
  // The Android app looks up exactly this asset in the release matching its version.
  assert.match(release, /test -s "release\/openaide-app-server-android-arm64-\$RELEASE_VERSION\.tar\.gz"/);
  assert.match(release, /release\/openaide-app-server-android-arm64-\*\.tar\.gz/);
  assert.match(release, /name: desktop-windows-x64\n/);
  assert.match(release, /node scripts\/package-app-server-archive\.mjs/);
  assert.match(release, /openaide-app-server" remote help/);
  assert.match(release, /test -s "release\/openaide-app-server-linux-x64-\$RELEASE_VERSION\.tar\.gz"/);
  assert.match(release, /release\/openaide-app-server-linux-x64-\*\.tar\.gz/);
  assert.doesNotMatch(`${artifactBuild}\n${vsixBuild}\n${desktopBuild}`, /extension_version=|--cwd/);
  assert.match(extensionPackage.scripts.build, /esbuild/);
  assert.match(extensionPackage.scripts.build, /--external:vscode/);
  assert.deepEqual(extensionPackage.extensionKind, ["workspace"]);
  assert.equal(extensionPackage.extensionDependencies, undefined);
  assert.doesNotMatch(`${artifactBuild}\n${vsixBuild}\n${desktopBuild}`, /notification-companion|apps\/vscode-notification-companion/);
  assert.doesNotMatch(release, /notification-companion|apps\/vscode-notification-companion/);
  assert.match(release, /Read release notes from version commit/);
  assert.match(release, /body_path: \$\{\{ steps\.release-notes\.outputs\.path \}\}/);
  assert.match(release, /draft: true/);
  assert.match(release, /gh release edit "\$GITHUB_REF_NAME" --draft=false/);
  assert.match(release, /\.immutable/);
  assert.match(release, /git merge-base --is-ancestor/);
  assert.doesNotMatch(release, /generate_release_notes: true/);
  assert.match(release, /reconcile-release-registry\.mjs marketplace/);
  assert.match(release, /VSCE_PAT: \$\{\{ secrets\.VSCE_PAT \}\}/);
  assert.match(release, /name: Reconcile Open VSX packages/);
  assert.match(release, /reconcile-release-registry\.mjs open-vsx/);
  assert.match(release, /OVSX_PAT: \$\{\{ secrets\.OVSX_PAT \}\}/);
  assert.match(release, /if: \$\{\{ !contains\(github\.ref_name, '-'\) \}\}/);
  assert.doesNotMatch(release, /openaide-web-assets|docker\/build-push-action/);
});

test("manual artifact builds can select VSIX, desktop, or all without publishing", () => {
  const workflow = readFileSync(path.join(repoRoot, ".github/workflows/build-vsix.yml"), "utf8");
  const vsixBuild = readFileSync(path.join(repoRoot, ".github/actions/package-vsix/action.yml"), "utf8");
  const desktopBuild = readFileSync(path.join(repoRoot, ".github/actions/package-desktop/action.yml"), "utf8");

  assert.match(workflow, /workflow_dispatch:/);
  assert.match(workflow, /workflow_call:/);
  assert.match(workflow, /options: \[all, vsix, desktop\]/);
  assert.match(workflow, /vsix_target:/);
  assert.match(workflow, /options: \[all, linux-x64, win32-x64, darwin-arm64\]/);
  assert.match(workflow, /resolve-release-artifact-graph\.mjs/);
  assert.match(vsixBuild, /actions\/upload-artifact@[0-9a-f]{40}/);
  assert.match(vsixBuild, /npm exec -- vsce package/);
  assert.match(workflow, /short_sha="\$\{GITHUB_SHA:0:7\}"/);
  assert.match(workflow, /version="\$\{base_version\}\.g\$\{short_sha\}"/);
  assert.match(workflow, /version="\$\{base_version\}-g\$\{short_sha\}"/);
  // Installable artifacts are named after the release asset they hold, without openaide-.
  assert.match(vsixBuild, /name: vscode-\$\{\{ inputs\.target \}\}\n/);
  assert.match(desktopBuild, /name: desktop-\$\{\{ steps\.target\.outputs\.artifact_platform \}\}\n/);
  assert.doesNotMatch(`${workflow}\n${vsixBuild}\n${desktopBuild}`, /artifact_suffix/);
  assert.doesNotMatch(`${workflow}\n${vsixBuild}\n${desktopBuild}`, /vsce publish/);
  assert.doesNotMatch(workflow, /action-gh-release|contents: write|push:\s*\n\s*tags:/);
});

test("artifact builds select only the requested package targets and required servers", () => {
  const linuxVsix = resolveReleaseArtifactGraph({
    artifacts: "vsix",
    vsixTarget: "linux-x64",
    desktopTarget: "all",
  });
  assert.deepEqual(linuxVsix.enabledNodes, ["server-linux-x64-musl", "vsix-linux-x64"]);
  assert.deepEqual(linuxVsix.dependencies["vsix-linux-x64"], ["server-linux-x64-musl"]);

  const windows = resolveReleaseArtifactGraph({
    artifacts: "all",
    vsixTarget: "win32-x64",
    desktopTarget: "win32-x64",
  });
  assert.deepEqual(windows.enabledNodes, [
    "server-linux-x64-musl",
    "server-win32-x64",
    "vsix-win32-x64",
    "desktop-win32-x64",
  ]);
  assert.deepEqual(windows.dependencies["vsix-win32-x64"], ["server-win32-x64"]);
  assert.deepEqual(windows.dependencies["desktop-win32-x64"], [
    "server-win32-x64",
    "server-linux-x64-musl",
  ]);

  const fullRelease = resolveReleaseArtifactGraph({
    artifacts: "all",
    vsixTarget: "all",
    desktopTarget: "all",
  });
  assert.deepEqual(fullRelease.enabledNodes, [
    "server-linux-x64-musl",
    "server-win32-x64",
    "server-darwin-arm64",
    "vsix-linux-x64",
    "vsix-win32-x64",
    "vsix-darwin-arm64",
    "desktop-win32-x64",
    "desktop-darwin-arm64",
  ]);
  assert.deepEqual(fullRelease.dependencies["vsix-linux-x64"], ["server-linux-x64-musl"]);

  const macos = resolveReleaseArtifactGraph({
    artifacts: "desktop",
    vsixTarget: "all",
    desktopTarget: "darwin-arm64",
  });
  // The macOS Desktop compiles in the checksum of the Linux App Server it installs over SSH.
  assert.deepEqual(macos.enabledNodes, [
    "server-linux-x64-musl",
    "server-darwin-arm64",
    "desktop-darwin-arm64",
  ]);

  assert.throws(
    () => resolveReleaseArtifactGraph({
      artifacts: "desktop",
      vsixTarget: "unsupported",
      desktopTarget: "all",
    }),
    /vsix_target must be/,
  );
});

function packageJson(relativePath) {
  return JSON.parse(readFileSync(path.join(repoRoot, relativePath), "utf8"));
}

function occurrences(value, search) {
  return value.split(search).length - 1;
}
