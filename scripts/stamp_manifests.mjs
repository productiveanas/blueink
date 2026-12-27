import fs from 'node:fs';
import path from 'node:path';

// Usage: node scripts/stamp_manifests.mjs <version> <path-to-SHA256SUMS.txt>
const [, , versionArg, sumsPath] = process.argv;
if (!versionArg || !sumsPath || !fs.existsSync(sumsPath)) {
  console.error('Usage: node scripts/stamp_manifests.mjs <version> <path-to-SHA256SUMS.txt>');
  process.exit(1);
}
const version = versionArg.replace(/^v/i, '').trim();
const sums = new Map();
for (const line of fs.readFileSync(sumsPath, 'utf8').split(/\r?\n/)) {
  const m = line.trim().match(/^([0-9a-fA-F]{64})\s+\*?(.+)$/);
  if (m) sums.set(path.basename(m[2].trim()), m[1].toLowerCase());
}

const getHash = (name) => sums.get(name) || null;
const winCli = getHash('blueink-cli-windows-x64.exe');
const linuxCli = getHash('blueink-cli-linux-x64');
const macCli = getHash('blueink-cli-macos-arm64');
const winSetup = getHash(`BlueInk_${version}_x64-setup.exe`);
const macDmg = getHash(`BlueInk_${version}_aarch64.dmg`);

const stamped = [];

// Scoop
const scoopPath = path.resolve('manifests/scoop/blueink.json');
const scoop = JSON.parse(fs.readFileSync(scoopPath, 'utf8'));
scoop.version = version;
scoop.architecture['64bit'].url = `https://github.com/productiveanas/blueink/releases/download/v${version}/blueink-cli-windows-x64.exe#/blueink.exe`;
if (winCli) {
  scoop.architecture['64bit'].hash = winCli;
  stamped.push(`scoop:${winCli.slice(0, 12)}`);
}
fs.writeFileSync(scoopPath, JSON.stringify(scoop, null, 2) + '\n', 'utf8');

// Homebrew formula
const formulaPath = path.resolve('manifests/homebrew/blueink.rb');
let formula = fs.readFileSync(formulaPath, 'utf8');
formula = formula.replace(/version "[^"]+"/, `version "${version}"`);
formula = formula.replace(/download\/v[^/]+\//g, `download/v${version}/`);
if (macCli) {
  formula = formula.replace(/(blueink-cli-macos-arm64"\s+sha256 ")[^"]+(")/, `$1${macCli}$2`);
  stamped.push(`brew-mac:${macCli.slice(0, 12)}`);
}
if (linuxCli) {
  formula = formula.replace(/(blueink-cli-linux-x64"\s+sha256 ")[^"]+(")/, `$1${linuxCli}$2`);
  stamped.push(`brew-linux:${linuxCli.slice(0, 12)}`);
}
fs.writeFileSync(formulaPath, formula, 'utf8');

// Homebrew cask
const caskPath = path.resolve('manifests/homebrew/Casks/blueink.rb');
let cask = fs.readFileSync(caskPath, 'utf8');
cask = cask.replace(/version "[^"]+"/, `version "${version}"`);
if (macDmg) {
  cask = cask.replace(/sha256 "[^"]+"/, `sha256 "${macDmg}"`);
  stamped.push(`cask:${macDmg.slice(0, 12)}`);
}
fs.writeFileSync(caskPath, cask, 'utf8');

// WinGet
for (const file of [
  'manifests/winget/ProductiveAnas.BlueInk.yaml',
  'manifests/winget/ProductiveAnas.BlueInk.installer.yaml',
  'manifests/winget/ProductiveAnas.BlueInk.locale.en-US.yaml',
]) {
  const p = path.resolve(file);
  let txt = fs.readFileSync(p, 'utf8');
  txt = txt.replace(/PackageVersion:\s+\S+/, `PackageVersion: ${version}`);
  if (file.endsWith('.installer.yaml')) {
    txt = txt.replace(/download\/v[^/]+\/BlueInk_[^_]+_x64-setup\.exe/, `download/v${version}/BlueInk_${version}_x64-setup.exe`);
    if (winSetup) {
      txt = txt.replace(/InstallerSha256:\s+\S+/, `InstallerSha256: ${winSetup.toUpperCase()}`);
      stamped.push(`winget:${winSetup.slice(0, 12)}`);
    }
  }
  fs.writeFileSync(p, txt, 'utf8');
}

console.log(`STAMP_MANIFESTS_OK version=${version} stamped=[${stamped.join(', ')}]`);
