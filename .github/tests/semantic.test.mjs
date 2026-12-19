import test from "node:test";
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
function compare(path, before, after) {
    return (
        execFileSync("python3", [".github/version-only.py", path], {
            input: JSON.stringify({ before, after }),
            encoding: "utf8",
            stdio: ["pipe", "pipe", "pipe"],
        }).trim() === "true"
    );
}
test("real semantic boundary admits package/lock versions and rejects other fields", () => {
    const manifest = readFileSync("crates/onevcs-testing/Cargo.toml", "utf8");
    const bumpedPackage = manifest.replace(
        /^version = "[^"]+"/m,
        'version = "9.8.7"',
    );
    assert.notEqual(
        bumpedPackage,
        manifest,
        "the fixture must actually change the package version",
    );
    assert.equal(
        compare("crates/onevcs-testing/Cargo.toml", manifest, bumpedPackage),
        true,
    );
    assert.equal(
        compare(
            "crates/onevcs-testing/Cargo.toml",
            manifest,
            manifest.replace(/version = "=[^"]+"/, 'version = "=9.8.7"'),
        ),
        true,
    );
    assert.equal(
        compare(
            "crates/onevcs-testing/Cargo.toml",
            manifest,
            manifest.replace('features = ["testing"]', "features = []"),
        ),
        false,
    );
    assert.equal(
        compare(
            "crates/onevcs-testing/Cargo.toml",
            manifest,
            manifest.replace('version = "=0.49.0"', 'version = "^0.49.0"'),
        ),
        false,
    );
    const usage = readFileSync("crates/onevcs-usage/Cargo.toml", "utf8");
    const bumpedUsage = usage.replace(/^version = "[^"]+"/m, 'version = "9.8.7"');
    assert.equal(compare("crates/onevcs-usage/Cargo.toml", usage, bumpedUsage), true);
    assert.equal(
        compare("crates/onevcs-usage/Cargo.toml", usage, bumpedUsage.replace('name = "onevcs_usage"', 'name = "other"')),
        false,
    );
    const report = readFileSync("crates/onevcs-usage-report/Cargo.toml", "utf8");
    const bumpedReport = report.replace(/version = "\d+\.\d+\.\d+"/g, 'version = "9.8.7"');
    assert.equal(compare("crates/onevcs-usage-report/Cargo.toml", report, bumpedReport), true);
    assert.equal(
        compare("crates/onevcs-usage-report/Cargo.toml", report, bumpedReport.replace('name = "onevcs_usage_report"', 'name = "other"')),
        false,
    );
    const lock =
        'version = 4\n[[package]]\nname = "onevcs"\nversion = "0.1.0"\n[[package]]\nname = "consumer"\nversion = "1.0.0"\ndependencies = ["onevcs 0.1.0"]\n';
    assert.equal(
        compare("compat/Cargo.lock", lock, lock.replaceAll("0.1.0", "0.2.0")),
        true,
    );
    assert.equal(
        compare("compat/Cargo.lock", lock, lock.replace("1.0.0", "2.0.0")),
        false,
    );
    const usageLock = lock.replaceAll("onevcs", "onevcs-usage");
    assert.equal(
        compare("Cargo.lock", usageLock, usageLock.replaceAll("0.1.0", "0.2.0")),
        true,
    );
    assert.equal(compare("Cargo.lock", lock, lock.replace("0.1.0", "garbage")), false);
    assert.throws(() => compare("Cargo.lock", lock, "not TOML"));
});

test("every package release-plz versions is one whose release the classifier admits", () => {
    const packages = [...readFileSync("release-plz.toml", "utf8").matchAll(/^\[\[package\]\]\nname = "([^"]+)"/gm)].map((m) => m[1]);
    const paths = JSON.parse(readFileSync(".github/release-only-paths.json", "utf8"));
    // `onevcs` keeps its changelog at the repository root (`changelog_path`).
    assert.deepEqual(
        [...paths.changelogs].sort(),
        packages.map((name) => (name === "onevcs" ? "CHANGELOG.md" : `crates/${name}/CHANGELOG.md`)).sort(),
    );
    assert.deepEqual(
        paths.semantic.filter((path) => path.endsWith("Cargo.toml")).sort(),
        packages.map((name) => `crates/${name}/Cargo.toml`).sort(),
    );
    for (const name of packages) {
        const manifest = `[package]\nname = "${name}"\nversion = "0.1.0"\n`;
        assert.equal(compare(`crates/${name}/Cargo.toml`, manifest, manifest.replace("0.1.0", "0.2.0")), true, name);
    }
});

test("semantic CLI rejects malformed invocation/input separately from a valid negative answer", () => {
    for (const [args, input] of [[[], "{}"], [["unsupported-path"], JSON.stringify({before: '[package]\nname="onevcs"\nversion="0.1.0"', after: '[package]\nname="onevcs"\nversion="0.2.0"'})], [["Cargo.lock"], "{"], [["Cargo.lock"], "null"], [["Cargo.lock"], JSON.stringify({before: 1, after: []})]]) {
        const run = spawnSync("python3", [".github/version-only.py", ...args], {input, encoding: "utf8"});
        assert.notEqual(run.status, 0);
        assert.equal(run.stdout, "");
        assert.match(run.stderr, /ACTION:/);
    }
    assert.equal(compare("Cargo.lock", "version = 4", "version = 4"), false);
});
