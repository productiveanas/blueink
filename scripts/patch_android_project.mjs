import fs from 'node:fs';
import path from 'node:path';

const tauriDir = path.resolve('apps/desktop/src-tauri');
const genMain = path.join(tauriDir, 'gen/android/app/src/main');
const srcDir = path.join(tauriDir, 'android-src');
const pkgDir = path.join(genMain, 'java/dev/blueink/app');
const xmlDir = path.join(genMain, 'res/xml');

if (!fs.existsSync(genMain)) {
  throw new Error(`Android project not initialized yet at ${genMain}. Run tauri android init --ci first.`);
}

fs.mkdirSync(pkgDir, { recursive: true });
fs.mkdirSync(xmlDir, { recursive: true });

fs.copyFileSync(
  path.join(srcDir, 'res/xml/network_security_config.xml'),
  path.join(xmlDir, 'network_security_config.xml')
);
fs.copyFileSync(
  path.join(srcDir, 'BlueInkTransferService.kt'),
  path.join(pkgDir, 'BlueInkTransferService.kt')
);
fs.copyFileSync(
  path.join(srcDir, 'MainActivity.kt'),
  path.join(pkgDir, 'MainActivity.kt')
);

// Patch AndroidManifest.xml with required permissions, network security config, service, and share intents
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
];
const missingPerms = permissions
  .filter((p) => !manifest.includes(`android:name="${p}"`))
  .map((p) => `    <uses-permission android:name="${p}" />`)
  .join('\n');

if (missingPerms) {
  manifest = manifest.replace(
    /<application/,
    `${missingPerms}\n    <application`
  );
}

if (!manifest.includes('android:networkSecurityConfig')) {
  manifest = manifest.replace(
    /<application\b/,
    '<application android:networkSecurityConfig="@xml/network_security_config"'
  );
}

if (!manifest.includes('android:launchMode=')) {
  manifest = manifest.replace(
    /<activity\b([^>]*android:name="\.MainActivity")/,
    '<activity android:launchMode="singleTask"$1'
  );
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
  manifest = manifest.replace(
    /(<\/intent-filter>)(\s*<\/activity>)/,
    `$1${shareFilters}$2`
  );
}

if (!manifest.includes('BlueInkTransferService')) {
  const svc = `
        <service
            android:name=".BlueInkTransferService"
            android:exported="false"
            android:foregroundServiceType="dataSync" />`;
  manifest = manifest.replace('</application>', `${svc}\n    </application>`);
}

fs.writeFileSync(manifestPath, manifest, 'utf8');

// Patch build.gradle.kts: compileSdk/targetSdk 35, minSdk 24, DocumentFile dep, env-driven release signing
const gradlePath = path.join(tauriDir, 'gen/android/app/build.gradle.kts');
let gradle = fs.readFileSync(gradlePath, 'utf8');

gradle = gradle
  .replace(/compileSdk\s*=\s*\d+/, 'compileSdk = 35')
  .replace(/targetSdk\s*=\s*\d+/, 'targetSdk = 35')
  .replace(/minSdk\s*=\s*\d+/, 'minSdk = 24');

if (!gradle.includes('androidx.documentfile:documentfile')) {
  gradle = gradle.replace(
    /dependencies\s*\{/,
    'dependencies {\n    implementation("androidx.documentfile:documentfile:1.0.1")'
  );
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
console.log('PATCH_ANDROID_PROJECT_OK');
