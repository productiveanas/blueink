import fs from 'node:fs';
import path from 'node:path';
import { execSync } from 'node:child_process';

const tauriDir = path.resolve('apps/desktop/src-tauri');
const genMain = path.join(tauriDir, 'gen/android/app/src/main');
const srcDir = path.join(tauriDir, 'android-src');
const pkgDir = path.join(genMain, 'java/dev/blueink/app');
const resDir = path.join(genMain, 'res');
const xmlDir = path.join(resDir, 'xml');
const drawableDir = path.join(resDir, 'drawable');
const anyDpiDir = path.join(resDir, 'mipmap-anydpi-v26');

if (!fs.existsSync(genMain)) {
  throw new Error(`Android project not initialized yet at ${genMain}. Run tauri android init --ci first.`);
}

fs.mkdirSync(pkgDir, { recursive: true });
fs.mkdirSync(xmlDir, { recursive: true });
fs.mkdirSync(drawableDir, { recursive: true });
fs.mkdirSync(anyDpiDir, { recursive: true });

// Copy network security config, FileProvider paths, and Kotlin sources
fs.copyFileSync(path.join(srcDir, 'res/xml/network_security_config.xml'), path.join(xmlDir, 'network_security_config.xml'));
fs.copyFileSync(path.join(srcDir, 'res/xml/file_paths.xml'), path.join(xmlDir, 'file_paths.xml'));
fs.copyFileSync(path.join(srcDir, 'BlueInkTransferService.kt'), path.join(pkgDir, 'BlueInkTransferService.kt'));
fs.copyFileSync(path.join(srcDir, 'BleProximityManager.kt'), path.join(pkgDir, 'BleProximityManager.kt'));
fs.copyFileSync(path.join(srcDir, 'MainActivity.kt'), path.join(pkgDir, 'MainActivity.kt'));

// Copy BlueInk Adaptive Droplet Icon XML drawables & mipmap-anydpi-v26 descriptors
for (const name of ['ic_launcher_background.xml', 'ic_launcher_foreground.xml', 'ic_launcher_monochrome.xml']) {
  fs.copyFileSync(path.join(srcDir, 'res/drawable', name), path.join(drawableDir, name));
}
for (const name of ['ic_launcher.xml', 'ic_launcher_round.xml']) {
  fs.copyFileSync(path.join(srcDir, 'res/mipmap-anydpi-v26', name), path.join(anyDpiDir, name));
}

// Replace EVERY generated mipmap-* PNG icon with BlueInk's real droplet icon so zero Tauri defaults remain
const masterIcon = path.join(tauriDir, 'icons/icon.png');
if (fs.existsSync(masterIcon)) {
  const densities = {
    'mipmap-mdpi': 48,
    'mipmap-hdpi': 72,
    'mipmap-xhdpi': 96,
    'mipmap-xxhdpi': 144,
    'mipmap-xxxhdpi': 192,
  };
  let hasPillow = false;
  try {
    execSync('python3 -c "from PIL import Image"', { stdio: 'ignore' });
    hasPillow = true;
  } catch {
    hasPillow = false;
  }
  for (const [folder, px] of Object.entries(densities)) {
    const dir = path.join(resDir, folder);
    fs.mkdirSync(dir, { recursive: true });
    for (const fileName of ['ic_launcher.png', 'ic_launcher_round.png', 'ic_launcher_foreground.png']) {
      const target = path.join(dir, fileName);
      if (hasPillow) {
        const size = fileName.includes('foreground') ? Math.round(px * 2.25) : px;
        execSync(`python3 -c "from PIL import Image; im=Image.open(r'${masterIcon}').convert('RGBA').resize((${size},${size}), Image.Resampling.LANCZOS); im.save(r'${target}')"`);
      } else {
        fs.copyFileSync(masterIcon, target);
      }
    }
  }
  console.log('BLUEINK_ADAPTIVE_ICON_REPLACED=true');
}

// Patch AndroidManifest.xml with permissions, FileProvider, network security config, service, and share intents
const manifestPath = path.join(genMain, 'AndroidManifest.xml');
let manifest = fs.readFileSync(manifestPath, 'utf8');

const permissions = [
  'android.permission.INTERNET',
  'android.permission.ACCESS_NETWORK_STATE',
  'android.permission.ACCESS_WIFI_STATE',
  'android.permission.CHANGE_WIFI_MULTICAST_STATE',
  'android.permission.WAKE_LOCK',
  'android.permission.FOREGROUND_SERVICE',
  'android.permission.FOREGROUND_SERVICE_DATA_SYNC',
  'android.permission.POST_NOTIFICATIONS',
  'android.permission.CAMERA',
  'android.permission.RECORD_AUDIO',
  'android.permission.REQUEST_INSTALL_PACKAGES',
  'android.permission.BLUETOOTH_SCAN',
  'android.permission.BLUETOOTH_ADVERTISE',
  'android.permission.BLUETOOTH_CONNECT',
];
const missingPerms = permissions
  .filter((p) => !manifest.includes(`android:name="${p}"`))
  .map((p) =>
    p === 'android.permission.BLUETOOTH_SCAN'
      ? `    <uses-permission android:name="${p}" android:usesPermissionFlags="neverForLocation" />`
      : `    <uses-permission android:name="${p}" />`
  )
  .join('\n');

const bleLegacy = `
    <uses-permission android:name="android.permission.BLUETOOTH" android:maxSdkVersion="30" />
    <uses-permission android:name="android.permission.BLUETOOTH_ADMIN" android:maxSdkVersion="30" />
    <uses-feature android:name="android.hardware.bluetooth_le" android:required="false" />`;

if (missingPerms) {
  manifest = manifest.replace(/<application/, `${missingPerms}\n    <application`);
}
if (!manifest.includes('android.hardware.bluetooth_le')) {
  manifest = manifest.replace(/<application/, `${bleLegacy}\n    <application`);
}

if (!manifest.includes('android:networkSecurityConfig')) {
  manifest = manifest.replace(/<application\b/, '<application android:networkSecurityConfig="@xml/network_security_config"');
}

if (!manifest.includes('android:launchMode=')) {
  manifest = manifest.replace(/<activity\b([^>]*android:name="\.MainActivity")/, '<activity android:launchMode="singleTask"$1');
}

if (!manifest.includes('android:windowSoftInputMode=')) {
  manifest = manifest.replace(/<activity\b([^>]*android:name="\.MainActivity")/, '<activity android:windowSoftInputMode="adjustResize"$1');
}

if (!manifest.includes('android.intent.action.SEND')) {
  const shareFilters = `
            <intent-filter>
                <action android:name="android.intent.action.SEND" />
                <category android:name="android.intent.category.DEFAULT" />
                <data android:mimeType="*/*" />
            </intent-filter>
            <intent-filter>
                <action android:name="android.intent.action.SEND" />
                <category android:name="android.intent.category.DEFAULT" />
                <data android:mimeType="text/plain" />
            </intent-filter>
            <intent-filter>
                <action android:name="android.intent.action.SEND_MULTIPLE" />
                <category android:name="android.intent.category.DEFAULT" />
                <data android:mimeType="*/*" />
            </intent-filter>`;
  manifest = manifest.replace(/(<\/intent-filter>)(\s*<\/activity>)/, `$1${shareFilters}$2`);
}

if (!manifest.includes('BlueInkTransferService')) {
  const svc = `
        <service
            android:name=".BlueInkTransferService"
            android:exported="false"
            android:foregroundServiceType="dataSync" />`;
  manifest = manifest.replace('</application>', `${svc}\n    </application>`);
}

if (!manifest.includes('androidx.core.content.FileProvider')) {
  const provider = `
        <provider
            android:name="androidx.core.content.FileProvider"
            android:authorities="\${applicationId}.fileprovider"
            android:exported="false"
            android:grantUriPermissions="true">
            <meta-data
                android:name="android.support.FILE_PROVIDER_PATHS"
                android:resource="@xml/file_paths" />
        </provider>`;
  manifest = manifest.replace('</application>', `${provider}\n    </application>`);
}

fs.writeFileSync(manifestPath, manifest, 'utf8');

// Patch build.gradle.kts: compileSdk >= 36 (required by tauri-android/plugins), targetSdk 35, minSdk 24, DocumentFile dep, env-driven release signing
const gradlePath = path.join(tauriDir, 'gen/android/app/build.gradle.kts');
let gradle = fs.readFileSync(gradlePath, 'utf8');

gradle = gradle
  .replace(/compileSdk\s*=\s*(\d+)/, (_, n) => `compileSdk = ${Math.max(36, Number(n))}`)
  .replace(/targetSdk\s*=\s*\d+/, 'targetSdk = 35')
  .replace(/minSdk\s*=\s*\d+/, 'minSdk = 24');

if (!gradle.includes('androidx.documentfile:documentfile')) {
  gradle = gradle.replace(/dependencies\s*\{/, 'dependencies {\n    implementation("androidx.documentfile:documentfile:1.0.1")');
}

if (!gradle.includes('signingConfigs')) {
  const signingBlock = `
    signingConfigs {
        create("release") {
            val ksPath = System.getenv("ANDROID_KEYSTORE_PATH")
            if (!ksPath.isNullOrBlank()) {
                storeFile = file(ksPath)
                storePassword = System.getenv("ANDROID_KEYSTORE_PASSWORD")
                keyAlias = System.getenv("ANDROID_KEY_ALIAS")
                keyPassword = System.getenv("ANDROID_KEY_PASSWORD")
            }
        }
    }
`;
  gradle = gradle.replace(/buildTypes\s*\{/, `${signingBlock}\n    buildTypes {`);
  gradle = gradle.replace(
    /getByName\("release"\)\s*\{/,
    'getByName("release") {\n            if (!System.getenv("ANDROID_KEYSTORE_PATH").isNullOrBlank()) { signingConfig = signingConfigs.getByName("release") }'
  );
}

fs.writeFileSync(gradlePath, gradle, 'utf8');

// Ensure Gradle BuildTask invokes the global `tauri` binary directly instead of `npm run tauri`
const buildSrcDir = path.join(tauriDir, 'gen/android/buildSrc');
function walkKt(dir) {
  if (!fs.existsSync(dir)) return [];
  const out = [];
  for (const ent of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, ent.name);
    if (ent.isDirectory()) out.push(...walkKt(full));
    else if (ent.name === 'BuildTask.kt') out.push(full);
  }
  return out;
}
for (const ktPath of walkKt(buildSrcDir)) {
  let kt = fs.readFileSync(ktPath, 'utf8');
  const before = kt;
  kt = kt.replace(/val executable = """(npm|pnpm|yarn|bun|npx)"""/g, 'val executable = """tauri"""');
  kt = kt.replace(/args\.addAll\(listOf\("run",\s*"--",\s*"tauri",\s*/g, 'args.addAll(listOf(');
  kt = kt.replace(/args\.addAll\(listOf\("run",\s*"tauri",\s*/g, 'args.addAll(listOf(');
  kt = kt.replace(/listOf\("run",\s*"--",\s*"tauri"\)/g, 'emptyList<String>()');
  kt = kt.replace(/executable = "npm"/g, 'executable = "tauri"');
  kt = kt.replace(/val executable = "npm"/g, 'val executable = "tauri"');
  if (kt !== before) {
    fs.writeFileSync(ktPath, kt, 'utf8');
    console.log('PATCHED_BUILD_TASK', ktPath);
  }
}

console.log('PATCH_ANDROID_PROJECT_OK');
