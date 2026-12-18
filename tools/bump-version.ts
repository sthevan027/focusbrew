// Uso:
//   bun run tools/bump-version.ts 0.8.1              → grava a versão
//   bun run tools/bump-version.ts --check v0.8.1     → verifica se bate
import { validateVersion, bumpVersionInAllFiles, checkVersionsMatch, versionTag } from "./version";

const [mode, arg] = process.argv.slice(2);

if (mode === "--check") {
  if (!arg) {
    console.error("uso: bun run tools/bump-version.ts --check <tag>");
    process.exit(1);
  }

  const { match, diverged } = checkVersionsMatch(arg);
  if (match) {
    console.log(`✓ versão bate com tag ${versionTag(arg)}`);
    process.exit(0);
  } else {
    console.error(`✗ versão diverge em:`);
    diverged.forEach((file) => console.error(`  ${file}`));
    process.exit(1);
  }
} else if (mode) {
  try {
    validateVersion(mode);
    bumpVersionInAllFiles(mode);
    console.log(`versão bumped para ${mode}`);
  } catch (err) {
    console.error(`erro: ${err instanceof Error ? err.message : String(err)}`);
    process.exit(1);
  }
} else {
  console.error("uso:");
  console.error("  bun run tools/bump-version.ts <versão>       # grava a versão");
  console.error("  bun run tools/bump-version.ts --check <tag>  # verifica versão");
  process.exit(1);
}
