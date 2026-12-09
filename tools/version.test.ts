import { describe, expect, it, beforeEach, afterEach } from "vitest";
import { writeFileSync, readFileSync, mkdirSync, rmSync } from "node:fs";
import { join } from "node:path";
import {
  validateVersion,
  versionTag,
  readPackageJsonVersion,
  readCargoTomlVersion,
  readTauriConfVersion,
  readCargoLockVersion,
  writePackageJsonVersion,
  writeCargoTomlVersion,
  writeTauriConfVersion,
  writeCargoLockVersion,
  getCurrentVersions,
  checkVersionsMatch,
  bumpVersionInAllFiles,
} from "./version";

const testDir = "test-version-tmp";

beforeEach(() => {
  mkdirSync(testDir, { recursive: true });
  mkdirSync(join(testDir, "src-tauri"), { recursive: true });

  // package.json
  writeFileSync(join(testDir, "package.json"), JSON.stringify({ version: "0.8.0", name: "focusbrew" }, null, 2) + "\n");

  // Cargo.toml
  const cargoToml = `[package]
name = "focusbrew"
version = "0.8.0"
description = "test"`;
  writeFileSync(join(testDir, "src-tauri", "Cargo.toml"), cargoToml);

  // tauri.conf.json
  writeFileSync(
    join(testDir, "src-tauri", "tauri.conf.json"),
    JSON.stringify({ version: "0.8.0", productName: "focusbrew" }, null, 2) + "\n"
  );

  // Cargo.lock
  const cargoLock = `[[package]]
name = "focusbrew"
version = "0.8.0"
dependencies = []`;
  writeFileSync(join(testDir, "src-tauri", "Cargo.lock"), cargoLock);

  process.chdir(testDir);
});

afterEach(() => {
  process.chdir("..");
  rmSync(testDir, { recursive: true, force: true });
});

describe("validateVersion", () => {
  it("accepts valid semver", () => {
    expect(() => validateVersion("0.8.0")).not.toThrow();
    expect(() => validateVersion("1.0.0")).not.toThrow();
    expect(() => validateVersion("0.8.1-beta.1")).not.toThrow();
    expect(() => validateVersion("1.0.0-rc.1")).not.toThrow();
  });

  it("rejects invalid semver", () => {
    expect(() => validateVersion("0.8")).toThrow(/semver/);
    expect(() => validateVersion("latest")).toThrow(/semver/);
    expect(() => validateVersion("v0.8.0")).toThrow(/semver/);
    expect(() => validateVersion("0.8.0.1")).toThrow(/semver/);
  });
});

describe("versionTag", () => {
  it("prefixes with v and strips existing v", () => {
    expect(versionTag("0.8.0")).toBe("v0.8.0");
    expect(versionTag("v0.8.0")).toBe("v0.8.0");
  });
});

describe("file reading", () => {
  it("reads package.json version", () => {
    const file = readPackageJsonVersion();
    expect(file.version).toBe("0.8.0");
    expect(file.path).toBe("package.json");
  });

  it("reads Cargo.toml version", () => {
    const file = readCargoTomlVersion();
    expect(file.version).toBe("0.8.0");
    expect(file.path.replace(/\\/g, "/")).toBe("src-tauri/Cargo.toml");
  });

  it("reads tauri.conf.json version", () => {
    const file = readTauriConfVersion();
    expect(file.version).toBe("0.8.0");
    expect(file.path.replace(/\\/g, "/")).toBe("src-tauri/tauri.conf.json");
  });

  it("reads Cargo.lock version", () => {
    const file = readCargoLockVersion();
    expect(file.version).toBe("0.8.0");
    expect(file.path.replace(/\\/g, "/")).toBe("src-tauri/Cargo.lock");
  });
});

describe("file writing", () => {
  it("writes package.json version without reformatting", () => {
    const file = readPackageJsonVersion();
    const newContent = writePackageJsonVersion(file, "0.8.1");
    const parsed = JSON.parse(newContent);
    expect(parsed.version).toBe("0.8.1");
    expect(parsed.name).toBe("focusbrew");
  });

  it("writes Cargo.toml version on the same line", () => {
    const file = readCargoTomlVersion();
    const newContent = writeCargoTomlVersion(file, "0.8.1");
    expect(newContent).toContain('version = "0.8.1"');
    expect(newContent).toContain('name = "focusbrew"');
  });

  it("writes tauri.conf.json version without reformatting", () => {
    const file = readTauriConfVersion();
    const newContent = writeTauriConfVersion(file, "0.8.1");
    const parsed = JSON.parse(newContent);
    expect(parsed.version).toBe("0.8.1");
    expect(parsed.productName).toBe("focusbrew");
  });

  it("writes Cargo.lock version in the focusbrew entry", () => {
    const file = readCargoLockVersion();
    const newContent = writeCargoLockVersion(file, "0.8.1");
    expect(newContent).toContain('name = "focusbrew"');
    expect(newContent).toContain('version = "0.8.1"');
  });
});

describe("getCurrentVersions", () => {
  it("returns all versions", () => {
    const versions = getCurrentVersions();
    expect(versions["package.json"]).toBe("0.8.0");
    expect(versions["src-tauri/Cargo.toml"]).toBe("0.8.0");
    expect(versions["src-tauri/tauri.conf.json"]).toBe("0.8.0");
    expect(versions["src-tauri/Cargo.lock"]).toBe("0.8.0");
  });
});

describe("checkVersionsMatch", () => {
  it("returns match true when all versions agree with tag", () => {
    const result = checkVersionsMatch("v0.8.0");
    expect(result.match).toBe(true);
    expect(result.diverged).toEqual([]);
  });

  it("returns match true when tag has no v prefix", () => {
    const result = checkVersionsMatch("0.8.0");
    expect(result.match).toBe(true);
    expect(result.diverged).toEqual([]);
  });

  it("returns match false and lists diverged files when versions differ", () => {
    writeFileSync(join("src-tauri", "Cargo.toml"), `version = "0.8.1"`);
    const result = checkVersionsMatch("0.8.0");
    expect(result.match).toBe(false);
    expect(result.diverged).toContain("src-tauri/Cargo.toml");
    expect(result.diverged.length).toBe(1);
  });
});

describe("bumpVersionInAllFiles", () => {
  it("updates all version files", () => {
    bumpVersionInAllFiles("0.8.1");
    const versions = getCurrentVersions();
    expect(versions["package.json"]).toBe("0.8.1");
    expect(versions["src-tauri/Cargo.toml"]).toBe("0.8.1");
    expect(versions["src-tauri/tauri.conf.json"]).toBe("0.8.1");
    expect(versions["src-tauri/Cargo.lock"]).toBe("0.8.1");
  });

  it("accepts prerelease versions", () => {
    bumpVersionInAllFiles("0.8.1-beta.1");
    const versions = getCurrentVersions();
    expect(versions["package.json"]).toBe("0.8.1-beta.1");
  });

  it("throws on invalid semver without modifying files", () => {
    expect(() => bumpVersionInAllFiles("invalid")).toThrow();
    const versions = getCurrentVersions();
    expect(versions["package.json"]).toBe("0.8.0");
  });

  it("preserves other fields in JSON files", () => {
    bumpVersionInAllFiles("0.8.1");
    const pkgJson = JSON.parse(readFileSync("package.json", "utf8"));
    expect(pkgJson.name).toBe("focusbrew");
    const tauriConf = JSON.parse(readFileSync(join("src-tauri", "tauri.conf.json"), "utf8"));
    expect(tauriConf.productName).toBe("focusbrew");
  });
});
