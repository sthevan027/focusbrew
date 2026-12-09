import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const SEMVER = /^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/;

export function validateVersion(version: string): void {
  if (!SEMVER.test(version)) {
    throw new Error(`version "${version}" is not a valid semver (x.y.z or x.y.z-prerelease)`);
  }
}

export function versionTag(version: string): string {
  return `v${version.replace(/^v/, "")}`;
}

export interface FileVersion {
  path: string;
  content: string;
  version: string;
}

export function readPackageJsonVersion(): FileVersion {
  const path = "package.json";
  const content = readFileSync(path, "utf8");
  const parsed = JSON.parse(content);
  return { path, content, version: parsed.version };
}

export function readCargoTomlVersion(): FileVersion {
  const path = join("src-tauri", "Cargo.toml");
  const content = readFileSync(path, "utf8");
  const match = content.match(/^version = "([^"]+)"$/m);
  if (!match) throw new Error(`version field not found in ${path}`);
  return { path, content, version: match[1] };
}

export function readTauriConfVersion(): FileVersion {
  const path = join("src-tauri", "tauri.conf.json");
  const content = readFileSync(path, "utf8");
  const parsed = JSON.parse(content);
  return { path, content, version: parsed.version };
}

export function readCargoLockVersion(): FileVersion {
  const path = join("src-tauri", "Cargo.lock");
  const content = readFileSync(path, "utf8");
  const match = content.match(/^\[\[package\]\]\s*\nname = "focusbrew"\s*\nversion = "([^"]+)"/m);
  if (!match) throw new Error(`focusbrew entry not found in ${path}`);
  return { path, content, version: match[1] };
}

export function writePackageJsonVersion(file: FileVersion, newVersion: string): string {
  const parsed = JSON.parse(file.content);
  parsed.version = newVersion;
  return JSON.stringify(parsed, null, 2) + "\n";
}

export function writeCargoTomlVersion(file: FileVersion, newVersion: string): string {
  return file.content.replace(/^version = "([^"]+)"$/m, `version = "${newVersion}"`);
}

export function writeTauriConfVersion(file: FileVersion, newVersion: string): string {
  const parsed = JSON.parse(file.content);
  parsed.version = newVersion;
  return JSON.stringify(parsed, null, 2) + "\n";
}

export function writeCargoLockVersion(file: FileVersion, newVersion: string): string {
  return file.content.replace(
    /^(\[\[package\]\]\s*\nname = "focusbrew"\s*\nversion = ")([^"]+)(")/m,
    `$1${newVersion}$3`
  );
}

export function getCurrentVersions(): Record<string, string> {
  return {
    "package.json": readPackageJsonVersion().version,
    "src-tauri/Cargo.toml": readCargoTomlVersion().version,
    "src-tauri/tauri.conf.json": readTauriConfVersion().version,
    "src-tauri/Cargo.lock": readCargoLockVersion().version,
  };
}

export function checkVersionsMatch(tag: string): { match: boolean; diverged: string[] } {
  const cleanTag = tag.replace(/^v/, "");
  const versions = getCurrentVersions();
  const diverged = Object.entries(versions)
    .filter(([, version]) => version !== cleanTag)
    .map(([path]) => path);
  return { match: diverged.length === 0, diverged };
}

export function bumpVersionInAllFiles(newVersion: string): void {
  validateVersion(newVersion);

  const pkgJson = readPackageJsonVersion();
  const cargoToml = readCargoTomlVersion();
  const tauriConf = readTauriConfVersion();
  const cargoLock = readCargoLockVersion();

  const newPkgJson = writePackageJsonVersion(pkgJson, newVersion);
  const newCargoToml = writeCargoTomlVersion(cargoToml, newVersion);
  const newTauriConf = writeTauriConfVersion(tauriConf, newVersion);
  const newCargoLock = writeCargoLockVersion(cargoLock, newVersion);

  writeFileSync(pkgJson.path, newPkgJson);
  writeFileSync(cargoToml.path, newCargoToml);
  writeFileSync(tauriConf.path, newTauriConf);
  writeFileSync(cargoLock.path, newCargoLock);
}
