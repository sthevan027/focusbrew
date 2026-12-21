// Builds focusbrew-tracker and puts it where Tauri expects a sidecar (`bundle.externalBin`):
// src-tauri/binaries/focusbrew-tracker-<target-triple>.exe. Tauri then copies it next to the
// app in the installer, and signs it with the same certificate as the app when signing is on.
//
// Needed before `tauri build`, and before `cargo test`/`cargo build` of src-tauri (tauri-build
// refuses to run when a listed sidecar is missing).
//
// Uso:
//   bun run tools/prepare-tracker.ts
import { copyFileSync, existsSync, mkdirSync } from "node:fs";
import { join } from "node:path";
import { spawnSync } from "node:child_process";

export function sidecarName(targetTriple: string): string {
  return `focusbrew-tracker-${targetTriple}.exe`;
}

function run(command: string, args: string[]): string {
  const result = spawnSync(command, args, { encoding: "utf8", stdio: ["ignore", "pipe", "inherit"] });
  if (result.status !== 0) {
    console.error(`✗ ${command} ${args.join(" ")} falhou`);
    process.exit(result.status ?? 1);
  }
  return result.stdout.trim();
}

if (import.meta.main) {
  const triple = run("rustc", ["--print", "host-tuple"]);
  if (!triple.includes("windows")) {
    console.error(`✗ o tracker só existe para Windows (alvo: ${triple})`);
    process.exit(1);
  }

  run("cargo", ["build", "--release", "--locked", "--manifest-path", "src-tauri-service/Cargo.toml"]);

  const built = join("src-tauri-service", "target", "release", "focusbrew-tracker.exe");
  if (!existsSync(built)) {
    console.error(`✗ não achei ${built}`);
    process.exit(1);
  }
  const folder = join("src-tauri", "binaries");
  mkdirSync(folder, { recursive: true });
  const target = join(folder, sidecarName(triple));
  copyFileSync(built, target);
  console.log(`✓ ${target}`);
}
