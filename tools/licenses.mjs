// Report all locked external packages, including build tools and inactive targets.
// cargo metadata resolves dependencies without building or running their code.
import { execFileSync } from "node:child_process";

const packages = new Map();
for (const dir of ["../", "../firmware/", "../firmware/browser/", "../flasher/"]) {
  const { packages: resolved } = JSON.parse(execFileSync("cargo", ["metadata", "--locked", "--format-version", "1"], {
    cwd: new URL(dir, import.meta.url), maxBuffer: 8 * 1024 * 1024,
  }));
  for (const pkg of resolved) {
    if (!pkg.source && pkg.license === "BSD-3-Clause") continue;
    if (!pkg.source || !pkg.license) throw new Error(`Check license for ${pkg.name} ${pkg.version}`);
    packages.set(pkg.id, [pkg.name, pkg.version, pkg.license]);
  }
}
for (const row of [...packages.values()].sort()) console.log(row.join("\t"));
