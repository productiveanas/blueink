import fs from 'node:fs';
import path from 'node:path';

const root = path.resolve(process.cwd());
const pkgVersion = JSON.parse(fs.readFileSync(path.join(root, 'apps/web/package.json'), 'utf8')).version;

function assert(cond, msg) {
  if (!cond) {
    console.error(`MANIFEST_VALIDATION_ERROR: ${msg}`);
    process.exit(1);
  }
}

// 1. Validate Scoop JSON
const scoopPath = path.join(root, 'manifests/scoop/blueink.json');
const scoop = JSON.parse(fs.readFileSync(scoopPath, 'utf8'));
assert(scoop.version === pkgVersion, `Scoop version ${scoop.version} != ${pkgVersion}`);
assert(typeof scoop.architecture?.['64bit']?.url === 'string', 'Scoop 64bit url missing');
assert(Array.isArray(scoop.bin) || typeof scoop.bin === 'string', 'Scoop bin missing');

// 2. Validate Homebrew Formula & Cask
const formula = fs.readFileSync(path.join(root, 'manifests/homebrew/blueink.rb'), 'utf8');
assert(/class\s+Blueink\s+<\s+Formula/.test(formula), 'Homebrew formula class missing');
assert(formula.includes(`version "${pkgVersion}"`), `Homebrew formula version != ${pkgVersion}`);
assert(formula.includes('def install') && formula.includes('end'), 'Homebrew formula install block missing');

const cask = fs.readFileSync(path.join(root, 'manifests/homebrew/Casks/blueink.rb'), 'utf8');
assert(/cask\s+"blueink"\s+do/.test(cask), 'Homebrew cask block missing');
assert(cask.includes(`version "${pkgVersion}"`), `Homebrew cask version != ${pkgVersion}`);
assert(cask.includes('app "BlueInk.app"'), 'Homebrew cask app missing');

// 3. Validate WinGet multi-file YAML manifests
const wingetVersion = fs.readFileSync(path.join(root, 'manifests/winget/ProductiveAnas.BlueInk.yaml'), 'utf8');
assert(wingetVersion.includes(`PackageVersion: ${pkgVersion}`), 'WinGet version mismatch');
assert(wingetVersion.includes('ManifestType: version'), 'WinGet version ManifestType missing');

const wingetInstaller = fs.readFileSync(path.join(root, 'manifests/winget/ProductiveAnas.BlueInk.installer.yaml'), 'utf8');
assert(wingetInstaller.includes(`PackageVersion: ${pkgVersion}`), 'WinGet installer version mismatch');
assert(wingetInstaller.includes(`BlueInk_${pkgVersion}_x64-setup.exe`), 'WinGet installer URL mismatch');
assert(wingetInstaller.includes('InstallerSha256:'), 'WinGet InstallerSha256 missing');

const wingetLocale = fs.readFileSync(path.join(root, 'manifests/winget/ProductiveAnas.BlueInk.locale.en-US.yaml'), 'utf8');
assert(wingetLocale.includes(`PackageVersion: ${pkgVersion}`), 'WinGet locale version mismatch');
assert(wingetLocale.includes('ManifestType: defaultLocale'), 'WinGet locale ManifestType missing');

console.log(`MANIFESTS_VALID_OK version=${pkgVersion}`);
