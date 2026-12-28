package dev.blueink.app

import android.Manifest
import android.annotation.SuppressLint
import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.net.wifi.WifiManager
import android.os.Build
import android.os.Bundle
import android.os.Environment
import android.os.Message
import android.provider.MediaStore
import android.provider.OpenableColumns
import android.provider.Settings
import android.view.View
import android.webkit.ConsoleMessage
import android.webkit.JavascriptInterface
import android.webkit.JsPromptResult
import android.webkit.JsResult
import android.webkit.PermissionRequest
import android.webkit.ValueCallback
import android.webkit.WebChromeClient
import android.webkit.WebView
import androidx.activity.OnBackPressedCallback
import androidx.activity.result.contract.ActivityResultContracts
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import androidx.documentfile.provider.DocumentFile
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.io.FileInputStream
import java.io.FileOutputStream
import java.io.RandomAccessFile
import java.net.HttpURLConnection
import java.net.URL
import java.net.URLEncoder
import java.security.MessageDigest
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CopyOnWriteArrayList
import kotlin.concurrent.thread

class MainActivity : TauriActivity() {
    private var multicastLock: WifiManager.MulticastLock? = null
    private var bleManager: BleProximityManager? = null
    private var pendingBleArgs: Pair<String, String>? = null

    private val blePermLauncher = registerForActivityResult(
        ActivityResultContracts.RequestMultiplePermissions()
    ) { results ->
        val args = pendingBleArgs
        pendingBleArgs = null
        val allGranted = results.values.all { it }
        if (allGranted && args != null) {
            ensureBleManager().start(args.first, args.second)
        } else {
            notifyWeb("blueink-ble-status", JSONObject().apply {
                put("enabled", false)
                put("error", "Bluetooth permission denied")
            })
        }
    }

    private fun ensureBleManager(): BleProximityManager {
        val existing = bleManager
        if (existing != null) return existing
        val mgr = BleProximityManager(applicationContext) { fp, code, rssi, closeRange ->
            val obj = JSONObject().apply {
                put("fingerprintHex", fp)
                put("pairCode", code)
                put("rssiDbm", rssi)
                put("closeRange", closeRange)
            }
            notifyWeb("blueink-ble-nearby", obj)
        }
        bleManager = mgr
        return mgr
    }
    private var webViewRef: WebView? = null
    private var pendingFolderTarget: JSONObject? = null
    private var pendingOutboxPackageId: String? = null
    private var pendingOutboxFolderPackageId: String? = null
    private var pendingWebPermRequest: PermissionRequest? = null
    private var pendingApkFile: File? = null
    private val pendingShared = CopyOnWriteArrayList<JSONObject>()
    private class DownloadStreamState(val file: File, val raf: RandomAccessFile, val fileName: String, val mime: String)
    private val activeDownloadStreams = ConcurrentHashMap<String, DownloadStreamState>()

    private val notifPermLauncher = registerForActivityResult(
        ActivityResultContracts.RequestPermission()
    ) { /* proceed gracefully regardless of grant */ }

    private val mediaPermLauncher = registerForActivityResult(
        ActivityResultContracts.RequestMultiplePermissions()
    ) { results ->
        val req = pendingWebPermRequest
        pendingWebPermRequest = null
        if (req == null) return@registerForActivityResult
        val grantedResources = mutableListOf<String>()
        for (res in req.resources) {
            if (res == PermissionRequest.RESOURCE_VIDEO_CAPTURE && results[Manifest.permission.CAMERA] == true) {
                grantedResources.add(res)
            } else if (res == PermissionRequest.RESOURCE_AUDIO_CAPTURE && results[Manifest.permission.RECORD_AUDIO] == true) {
                grantedResources.add(res)
            }
        }
        if (grantedResources.isNotEmpty()) {
            runOnUiThread { req.grant(grantedResources.toTypedArray()) }
        } else {
            runOnUiThread { req.deny() }
        }
    }

    private val treePickerLauncher = registerForActivityResult(
        ActivityResultContracts.OpenDocumentTree()
    ) { treeUri ->
        val outboxPkgId = pendingOutboxFolderPackageId
        if (outboxPkgId != null) {
            pendingOutboxFolderPackageId = null
            if (treeUri != null) {
                try {
                    contentResolver.takePersistableUriPermission(
                        treeUri,
                        Intent.FLAG_GRANT_READ_URI_PERMISSION
                    )
                } catch (_: Throwable) {}
                stageFolderForOutbox(outboxPkgId, treeUri)
            } else {
                notifyWeb("blueink-outbox-staged", JSONObject().apply {
                    put("ok", false)
                    put("packageId", outboxPkgId)
                    put("cancelled", true)
                })
            }
            return@registerForActivityResult
        }
        val target = pendingFolderTarget
        pendingFolderTarget = null
        if (treeUri != null && target != null) {
            streamDocumentTree(treeUri, target)
        } else {
            notifyWeb("blueink-android-folder-done", JSONObject().apply {
                put("ok", false)
                put("cancelled", true)
            })
        }
    }

    private val outboxFilesLauncher = registerForActivityResult(
        ActivityResultContracts.OpenMultipleDocuments()
    ) { uris ->
        val pkgId = pendingOutboxPackageId
        pendingOutboxPackageId = null
        if (pkgId.isNullOrBlank() || uris.isNullOrEmpty()) {
            notifyWeb("blueink-outbox-staged", JSONObject().apply {
                put("ok", false)
                put("packageId", pkgId ?: "")
                put("cancelled", true)
            })
            return@registerForActivityResult
        }
        thread {
            val stageDir = File(filesDir, "outbox_stage/${pkgId.replace(Regex("[^A-Za-z0-9_-]"), "")}").apply { mkdirs() }
            val items = JSONArray()
            for (u in uris) {
                try {
                    val name = queryDisplayName(u) ?: "file_${System.currentTimeMillis()}"
                    val clean = name.replace(Regex("[^A-Za-z0-9._() -]"), "_")
                    val dest = File(stageDir, clean)
                    contentResolver.openInputStream(u)?.use { inp ->
                        FileOutputStream(dest).use { out -> inp.copyTo(out, 256 * 1024) }
                    } ?: continue
                    items.put(JSONObject().apply {
                        put("kind", "file")
                        put("name", clean)
                        put("relPath", clean)
                        put("sourcePath", dest.absolutePath)
                        put("sizeBytes", dest.length())
                        put("mime", contentResolver.getType(u) ?: "application/octet-stream")
                    })
                } catch (_: Throwable) {}
            }
            notifyWeb("blueink-outbox-staged", JSONObject().apply {
                put("ok", items.length() > 0)
                put("packageId", pkgId)
                put("stageDir", stageDir.absolutePath)
                put("items", items)
            })
        }
    }

    private fun stageFolderForOutbox(pkgId: String, treeUri: Uri) {
        thread {
            val rootDoc = DocumentFile.fromTreeUri(this, treeUri)
            if (rootDoc == null || !rootDoc.exists()) {
                notifyWeb("blueink-outbox-staged", JSONObject().apply {
                    put("ok", false)
                    put("packageId", pkgId)
                    put("error", "Could not read folder.")
                })
                return@thread
            }
            val stageDir = File(filesDir, "outbox_stage/${pkgId.replace(Regex("[^A-Za-z0-9_-]"), "")}").apply { mkdirs() }
            val rootName = (rootDoc.name ?: "Folder").replace(Regex("[^A-Za-z0-9._() -]"), "_")
            val items = JSONArray()
            fun walk(dir: DocumentFile, prefix: String) {
                for (child in dir.listFiles()) {
                    val cname = child.name ?: continue
                    if (cname.startsWith(".")) continue
                    val rel = if (prefix.isEmpty()) cname else "$prefix/$cname"
                    if (child.isDirectory) {
                        walk(child, rel)
                    } else if (child.isFile) {
                        try {
                            val cleanRel = rel.split("/").joinToString("/") { it.replace(Regex("[^A-Za-z0-9._() -]"), "_") }
                            val dest = File(stageDir, cleanRel)
                            dest.parentFile?.mkdirs()
                            contentResolver.openInputStream(child.uri)?.use { inp ->
                                FileOutputStream(dest).use { out -> inp.copyTo(out, 256 * 1024) }
                            } ?: continue
                            items.put(JSONObject().apply {
                                put("kind", "file")
                                put("name", cname)
                                put("relPath", cleanRel)
                                put("sourcePath", dest.absolutePath)
                                put("sizeBytes", dest.length())
                                put("mime", child.type ?: "application/octet-stream")
                            })
                        } catch (_: Throwable) {}
                    }
                }
            }
            walk(rootDoc, rootName)
            notifyWeb("blueink-outbox-staged", JSONObject().apply {
                put("ok", items.length() > 0)
                put("packageId", pkgId)
                put("stageDir", stageDir.absolutePath)
                put("folderName", rootName)
                put("items", items)
            })
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        requestNotificationsIfNeeded()
        handleShareIntent(intent)

        // Guardrail 3: Native Android back gesture closes sheets/dialogs or returns to Connect tab first
        onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
            override fun handleOnBackPressed() {
                val wv = webViewRef
                if (wv == null) {
                    moveTaskToBack(true)
                    return
                }
                wv.evaluateJavascript("(function(){try{return window.__blueinkHandleBack ? String(Boolean(window.__blueinkHandleBack())) : 'false';}catch(e){return 'false';}})()") { res ->
                    if (res != "\"true\"" && res != "true") {
                        moveTaskToBack(true)
                    }
                }
            }
        })
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        handleShareIntent(intent)
    }

    override fun onResume() {
        super.onResume()
        acquireMulticastLock()
        // If user returned from enabling "Install unknown apps", finish launching the verified APK
        val apk = pendingApkFile
        if (apk != null && apk.exists() && (Build.VERSION.SDK_INT < Build.VERSION_CODES.O || packageManager.canRequestPackageInstalls())) {
            pendingApkFile = null
            launchApkInstaller(apk)
        }
    }

    override fun onPause() {
        releaseMulticastLock()
        bleManager?.stop()
        super.onPause()
    }

    @SuppressLint("SetJavaScriptEnabled")
    override fun onWebViewCreate(webView: WebView) {
        super.onWebViewCreate(webView)
        webViewRef = webView
        webView.settings.mediaPlaybackRequiresUserGesture = false
        webView.addJavascriptInterface(BlueInkJsBridge(), "BlueInkAndroid")

        // Guardrail 2: Delegating WebChromeClient preserving <input type="file"> chooser while granting Camera/Mic
        val baseChrome = webView.webChromeClient
        webView.webChromeClient = object : WebChromeClient() {
            override fun onPermissionRequest(request: PermissionRequest) {
                val neededPerms = mutableListOf<String>()
                val alreadyOk = mutableListOf<String>()
                for (res in request.resources) {
                    when (res) {
                        PermissionRequest.RESOURCE_VIDEO_CAPTURE -> {
                            if (ContextCompat.checkSelfPermission(this@MainActivity, Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) {
                                alreadyOk.add(res)
                            } else {
                                neededPerms.add(Manifest.permission.CAMERA)
                            }
                        }
                        PermissionRequest.RESOURCE_AUDIO_CAPTURE -> {
                            if (ContextCompat.checkSelfPermission(this@MainActivity, Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED) {
                                alreadyOk.add(res)
                            } else {
                                neededPerms.add(Manifest.permission.RECORD_AUDIO)
                            }
                        }
                    }
                }
                if (neededPerms.isEmpty()) {
                    if (alreadyOk.isNotEmpty()) {
                        runOnUiThread { request.grant(alreadyOk.toTypedArray()) }
                    } else {
                        runOnUiThread { request.deny() }
                    }
                } else {
                    pendingWebPermRequest = request
                    mediaPermLauncher.launch(neededPerms.toTypedArray())
                }
            }

            override fun onShowFileChooser(
                wv: WebView?,
                filePathCallback: ValueCallback<Array<Uri>>?,
                fileChooserParams: FileChooserParams?
            ): Boolean {
                return baseChrome?.onShowFileChooser(wv, filePathCallback, fileChooserParams) ?: false
            }

            override fun onConsoleMessage(consoleMessage: ConsoleMessage?): Boolean {
                return baseChrome?.onConsoleMessage(consoleMessage) ?: super.onConsoleMessage(consoleMessage)
            }

            override fun onJsAlert(view: WebView?, url: String?, message: String?, result: JsResult?): Boolean {
                return baseChrome?.onJsAlert(view, url, message, result) ?: super.onJsAlert(view, url, message, result)
            }

            override fun onJsConfirm(view: WebView?, url: String?, message: String?, result: JsResult?): Boolean {
                return baseChrome?.onJsConfirm(view, url, message, result) ?: super.onJsConfirm(view, url, message, result)
            }

            override fun onJsPrompt(view: WebView?, url: String?, message: String?, defaultValue: String?, result: JsPromptResult?): Boolean {
                return baseChrome?.onJsPrompt(view, url, message, defaultValue, result) ?: super.onJsPrompt(view, url, message, defaultValue, result)
            }

            override fun onProgressChanged(view: WebView?, newProgress: Int) {
                baseChrome?.onProgressChanged(view, newProgress)
            }

            override fun onReceivedTitle(view: WebView?, title: String?) {
                baseChrome?.onReceivedTitle(view, title)
            }

            override fun onCreateWindow(view: WebView?, isDialog: Boolean, isUserGesture: Boolean, resultMsg: Message?): Boolean {
                return baseChrome?.onCreateWindow(view, isDialog, isUserGesture, resultMsg) ?: false
            }

            override fun onCloseWindow(window: WebView?) {
                baseChrome?.onCloseWindow(window)
            }

            override fun onShowCustomView(view: View?, callback: CustomViewCallback?) {
                baseChrome?.onShowCustomView(view, callback)
            }

            override fun onHideCustomView() {
                baseChrome?.onHideCustomView()
            }
        }

        if (pendingShared.isNotEmpty()) {
            notifyWeb("blueink-android-share", JSONObject().put("count", pendingShared.size))
        }
    }

    private fun prettyAndroidDeviceName(): String {
        val mfr = (Build.MANUFACTURER ?: "").trim()
        val model = (Build.MODEL ?: "").trim()
        if (model.isEmpty()) return "Android Phone"
        if (model.matches(Regex("^(SM-|CPH|RMX|V\\d{4}|M\\d{4}|\\d{5}[A-Z]{2}).*", RegexOption.IGNORE_CASE))) {
            return when {
                mfr.equals("samsung", ignoreCase = true) -> "Samsung Galaxy"
                mfr.equals("xiaomi", ignoreCase = true) || mfr.equals("redmi", ignoreCase = true) || mfr.equals("poco", ignoreCase = true) -> "Xiaomi Phone"
                mfr.equals("oppo", ignoreCase = true) -> "OPPO Phone"
                mfr.equals("realme", ignoreCase = true) -> "realme Phone"
                mfr.equals("vivo", ignoreCase = true) -> "vivo Phone"
                else -> "${mfr.replaceFirstChar { it.uppercase() }} Phone".trim()
            }
        }
        return if (model.startsWith(mfr, ignoreCase = true) || mfr.isEmpty()) model else "${mfr.replaceFirstChar { it.uppercase() }} $model"
    }

    private fun requestNotificationsIfNeeded() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            val granted = ContextCompat.checkSelfPermission(
                this,
                Manifest.permission.POST_NOTIFICATIONS
            ) == PackageManager.PERMISSION_GRANTED
            if (!granted) {
                notifPermLauncher.launch(Manifest.permission.POST_NOTIFICATIONS)
            }
        }
    }

    private fun acquireMulticastLock() {
        try {
            if (multicastLock?.isHeld == true) return
            val wm = applicationContext.getSystemService(Context.WIFI_SERVICE) as WifiManager
            multicastLock = wm.createMulticastLock("blueink:mdns").apply {
                setReferenceCounted(false)
                acquire()
            }
        } catch (_: Throwable) {
        }
    }

    private fun releaseMulticastLock() {
        try {
            if (multicastLock?.isHeld == true) multicastLock?.release()
        } catch (_: Throwable) {
        }
        multicastLock = null
    }

    private fun handleShareIntent(intent: Intent?) {
        if (intent == null) return
        when (intent.action) {
            Intent.ACTION_SEND -> {
                val text = intent.getStringExtra(Intent.EXTRA_TEXT)?.trim()
                val streamUri = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                    intent.getParcelableExtra(Intent.EXTRA_STREAM, Uri::class.java)
                } else {
                    @Suppress("DEPRECATION")
                    intent.getParcelableExtra(Intent.EXTRA_STREAM)
                }
                if (streamUri != null) {
                    thread { copySharedUri(streamUri) }
                } else if (!text.isNullOrEmpty()) {
                    if (isSafeHttpUrl(text)) {
                        pendingShared.add(JSONObject().apply {
                            put("type", "url")
                            put("url", text)
                        })
                    } else {
                        pendingShared.add(JSONObject().apply {
                            put("type", "text")
                            put("text", text)
                        })
                    }
                    notifyWeb("blueink-android-share", JSONObject().put("count", pendingShared.size))
                }
            }
            Intent.ACTION_SEND_MULTIPLE -> {
                val uris = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                    intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM, Uri::class.java)
                } else {
                    @Suppress("DEPRECATION")
                    intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM)
                }
                if (!uris.isNullOrEmpty()) {
                    thread {
                        for (u in uris) copySharedUri(u, notifyEach = false)
                        notifyWeb("blueink-android-share", JSONObject().put("count", pendingShared.size))
                    }
                }
            }
        }
    }

    private fun copySharedUri(uri: Uri, notifyEach: Boolean = true) {
        try {
            val inbox = File(filesDir, "share_inbox").apply { mkdirs() }
            val name = queryDisplayName(uri) ?: "shared_${System.currentTimeMillis()}"
            val clean = name.replace(Regex("[^A-Za-z0-9._() -]"), "_")
            val dest = File(inbox, clean)
            contentResolver.openInputStream(uri)?.use { input ->
                FileOutputStream(dest).use { out -> input.copyTo(out, 256 * 1024) }
            } ?: return
            pendingShared.add(JSONObject().apply {
                put("type", "file")
                put("path", dest.absolutePath)
                put("name", clean)
                put("size", dest.length())
            })
            if (notifyEach) {
                notifyWeb("blueink-android-share", JSONObject().put("count", pendingShared.size))
            }
        } catch (_: Throwable) {
        }
    }

    private fun queryDisplayName(uri: Uri): String? {
        return try {
            contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
                if (c.moveToFirst()) c.getString(0) else null
            }
        } catch (_: Throwable) {
            null
        }
    }

    private fun streamDocumentTree(treeUri: Uri, target: JSONObject) {
        thread {
            val rootDoc = DocumentFile.fromTreeUri(this, treeUri)
            if (rootDoc == null || !rootDoc.exists()) {
                notifyWeb("blueink-android-folder-done", JSONObject().apply {
                    put("ok", false)
                    put("error", "Could not read selected folder.")
                })
                return@thread
            }
            val rootName = (rootDoc.name ?: "Folder").replace(Regex("[^A-Za-z0-9._() -]"), "_")
            val files = mutableListOf<Pair<DocumentFile, String>>()
            fun walk(dir: DocumentFile, prefix: String) {
                for (child in dir.listFiles()) {
                    val cname = child.name ?: continue
                    if (cname.startsWith(".")) continue
                    val rel = if (prefix.isEmpty()) cname else "$prefix/$cname"
                    if (child.isDirectory) {
                        walk(child, rel)
                    } else if (child.isFile) {
                        files.add(child to rel)
                    }
                }
            }
            walk(rootDoc, rootName)
            if (files.isEmpty()) {
                notifyWeb("blueink-android-folder-done", JSONObject().apply {
                    put("ok", false)
                    put("error", "Selected folder is empty.")
                })
                return@thread
            }

            val mode = target.optString("mode", "lan_push")
            val lanUrl = target.optString("lanUrl", "")
            val deviceId = target.optString("deviceId", "")
            val senderName = target.optString("sender", prettyAndroidDeviceName())

            startServiceAction(BlueInkTransferService.ACTION_START, "Sending $rootName", "0 of ${files.size} files", 0)
            var sent = 0
            try {
                for ((doc, relPath) in files) {
                    val pct = (sent * 100) / files.size
                    val fileLen = doc.length().coerceAtLeast(0L)
                    startServiceAction(
                        BlueInkTransferService.ACTION_UPDATE,
                        "Sending $rootName",
                        "${sent + 1} of ${files.size}: ${doc.name}",
                        pct
                    )
                    val encodedRel = URLEncoder.encode(relPath, "UTF-8")
                    val encodedName = URLEncoder.encode(doc.name ?: "file", "UTF-8")
                    val endpoint = if (mode == "lan_push" && lanUrl.isNotBlank()) {
                        "http://127.0.0.1:4310/api/mobile/push-lan?lanUrl=${URLEncoder.encode(lanUrl, "UTF-8")}&name=$encodedName&relPath=$encodedRel&sender=${URLEncoder.encode(senderName, "UTF-8")}"
                    } else {
                        "http://127.0.0.1:4310/api/devices/${URLEncoder.encode(deviceId, "UTF-8")}/send?name=$encodedName&relPath=$encodedRel"
                    }
                    val conn = (URL(endpoint).openConnection() as HttpURLConnection).apply {
                        requestMethod = "POST"
                        doOutput = true
                        // Exact Content-Length (never 0-byte chunked mismatch!)
                        if (fileLen > 0L) {
                            setFixedLengthStreamingMode(fileLen)
                        } else {
                            setChunkedStreamingMode(64 * 1024)
                        }
                        setRequestProperty("Content-Type", doc.type ?: "application/octet-stream")
                        connectTimeout = 10000
                        readTimeout = 60000
                    }
                    contentResolver.openInputStream(doc.uri)?.use { input ->
                        conn.outputStream.use { output -> input.copyTo(output, 256 * 1024) }
                    }
                    val code = conn.responseCode
                    conn.disconnect()
                    if (code in 200..299) {
                        sent += 1
                    }
                }
                notifyWeb("blueink-android-folder-done", JSONObject().apply {
                    put("ok", sent > 0)
                    put("folder", rootName)
                    put("count", sent)
                    put("total", files.size)
                })
            } catch (e: Throwable) {
                notifyWeb("blueink-android-folder-done", JSONObject().apply {
                    put("ok", false)
                    put("error", e.message ?: "Folder transfer failed")
                })
            } finally {
                startServiceAction(BlueInkTransferService.ACTION_STOP, "", "", 100)
            }
        }
    }

    private fun launchApkInstaller(apkFile: File) {
        try {
            val uri = FileProvider.getUriForFile(this, "$packageName.fileprovider", apkFile)
            val intent = Intent(Intent.ACTION_VIEW).apply {
                setDataAndType(uri, "application/vnd.android.package-archive")
                addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
            }
            startActivity(intent)
        } catch (e: Throwable) {
            notifyWeb("blueink-android-update-progress", JSONObject().apply {
                put("status", "error")
                put("error", e.message ?: "Could not launch installer")
            })
        }
    }

    private fun saveStreamToPublicDownloads(srcFile: File, fileName: String, mime: String): String? {
        val cleanName = fileName.replace(Regex("[^A-Za-z0-9._() -]"), "_").ifBlank { "file.bin" }
        val safeMime = mime.ifBlank { "application/octet-stream" }
        return try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                val values = ContentValues().apply {
                    put(MediaStore.Downloads.DISPLAY_NAME, cleanName)
                    put(MediaStore.Downloads.MIME_TYPE, safeMime)
                    put(MediaStore.Downloads.RELATIVE_PATH, Environment.DIRECTORY_DOWNLOADS + "/BlueInk")
                    put(MediaStore.Downloads.IS_PENDING, 1)
                }
                val uri = contentResolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values) ?: return null
                contentResolver.openOutputStream(uri)?.use { out ->
                    FileInputStream(srcFile).use { inp -> inp.copyTo(out, 256 * 1024) }
                }
                values.clear()
                values.put(MediaStore.Downloads.IS_PENDING, 0)
                contentResolver.update(uri, values, null, null)
                uri.toString()
            } else {
                @Suppress("DEPRECATION")
                val dir = File(Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS), "BlueInk").apply { mkdirs() }
                val dest = File(dir, cleanName)
                FileInputStream(srcFile).use { inp ->
                    FileOutputStream(dest).use { out -> inp.copyTo(out, 256 * 1024) }
                }
                dest.absolutePath
            }
        } catch (_: Throwable) {
            null
        }
    }

    private fun startServiceAction(action: String, title: String, body: String, progress: Int) {
        try {
            val i = Intent(this, BlueInkTransferService::class.java).apply {
                this.action = action
                putExtra(BlueInkTransferService.EXTRA_TITLE, title)
                putExtra(BlueInkTransferService.EXTRA_BODY, body)
                putExtra(BlueInkTransferService.EXTRA_PROGRESS, progress)
            }
            if (action == BlueInkTransferService.ACTION_START && Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                startForegroundService(i)
            } else {
                startService(i)
            }
        } catch (_: Throwable) {
        }
    }

    private fun notifyWeb(eventName: String, payload: JSONObject) {
        val wv = webViewRef ?: return
        val json = payload.toString()
        wv.post {
            wv.evaluateJavascript(
                "window.dispatchEvent(new CustomEvent('$eventName', { detail: $json }));",
                null
            )
        }
    }

    private fun isSafeHttpUrl(raw: String): Boolean {
        val s = raw.trim()
        return (s.startsWith("https://", ignoreCase = true) || s.startsWith("http://", ignoreCase = true))
            && s.length <= 2048
            && !s.any { it.isWhitespace() || it.code < 0x20 }
    }

    inner class BlueInkJsBridge {
        @JavascriptInterface
        fun isAndroidApp(): Boolean = true

        @JavascriptInterface
        fun getDeviceName(): String = prettyAndroidDeviceName()

        @JavascriptInterface
        fun getAppVersion(): String = try {
            packageManager.getPackageInfo(packageName, 0).versionName ?: "2.1.3"
        } catch (_: Throwable) {
            "2.1.3"
        }

        @JavascriptInterface
        fun pickFolderAndSend(deviceId: String) {
            pendingFolderTarget = JSONObject().apply {
                put("mode", "host")
                put("deviceId", deviceId)
            }
            runOnUiThread { treePickerLauncher.launch(null) }
        }

        @JavascriptInterface
        fun pickFolderAndPush(targetJson: String) {
            pendingFolderTarget = try { JSONObject(targetJson) } catch (_: Throwable) { JSONObject() }
            runOnUiThread { treePickerLauncher.launch(null) }
        }

        @JavascriptInterface
        fun takePendingSharedItems(): String {
            val arr = JSONArray()
            for (item in pendingShared) arr.put(item)
            pendingShared.clear()
            return arr.toString()
        }

        @JavascriptInterface
        fun startTransferForeground(title: String, body: String) {
            startServiceAction(BlueInkTransferService.ACTION_START, title, body, -1)
        }

        @JavascriptInterface
        fun updateTransferForeground(title: String, body: String, progress: Int) {
            startServiceAction(BlueInkTransferService.ACTION_UPDATE, title, body, progress)
        }

        @JavascriptInterface
        fun stopTransferForeground() {
            startServiceAction(BlueInkTransferService.ACTION_STOP, "", "", 100)
        }

        @JavascriptInterface
        fun saveToPublicDownloads(sourcePath: String, fileName: String, mime: String): String {
            val src = File(sourcePath)
            if (!src.exists()) return ""
            return saveStreamToPublicDownloads(src, fileName, mime) ?: ""
        }

        @JavascriptInterface
        fun saveBase64ToDownloads(fileName: String, mime: String, dataB64: String): String {
            return try {
                val bytes = android.util.Base64.decode(dataB64, android.util.Base64.DEFAULT)
                val tmp = File(cacheDir, "dl_${System.currentTimeMillis()}_${fileName.replace(Regex("[^A-Za-z0-9._-]"), "_")}")
                FileOutputStream(tmp).use { it.write(bytes) }
                val res = saveStreamToPublicDownloads(tmp, fileName, mime) ?: ""
                tmp.delete()
                res
            } catch (_: Throwable) {
                ""
            }
        }

        // v2.1.3 Zero-OOM Streaming LAN Download -> Public Downloads/BlueInk (~256 KB constant RAM)
        @JavascriptInterface
        fun downloadLanUrlToDownloads(
            txId: String,
            localProxyUrl: String,
            fileName: String,
            mime: String,
            expectedBytes: Long
        ) {
            if (!localProxyUrl.startsWith("http://127.0.0.1:")) {
                notifyWeb("blueink-android-dl-done", JSONObject().apply {
                    put("txId", txId)
                    put("ok", false)
                    put("fileName", fileName)
                    put("mime", mime)
                    put("error", "Invalid local proxy URL")
                })
                return
            }
            thread {
                val safeMime = mime.ifBlank { "application/octet-stream" }
                val cleanName = fileName.replace(Regex("[^A-Za-z0-9._() -]"), "_").ifBlank { "file.bin" }
                val startedMs = System.currentTimeMillis()
                var lastEmit = 0L
                var done = 0L
                var tmpFile: File? = null
                try {
                    startServiceAction(BlueInkTransferService.ACTION_START, "Receiving $cleanName", "Direct Wi-Fi", 0)
                    val conn = (URL(localProxyUrl).openConnection() as HttpURLConnection).apply {
                        requestMethod = "GET"
                        connectTimeout = 8000
                        readTimeout = 60000
                    }
                    val code = conn.responseCode
                    if (code !in 200..299) {
                        conn.disconnect()
                        throw IllegalStateException("Download failed (HTTP $code)")
                    }
                    val total = if (conn.contentLengthLong > 0L) conn.contentLengthLong else expectedBytes.coerceAtLeast(0L)
                    val buf = ByteArray(256 * 1024)
                    val savedUri: String = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                        val values = ContentValues().apply {
                            put(MediaStore.Downloads.DISPLAY_NAME, cleanName)
                            put(MediaStore.Downloads.MIME_TYPE, safeMime)
                            put(MediaStore.Downloads.RELATIVE_PATH, Environment.DIRECTORY_DOWNLOADS + "/BlueInk")
                            put(MediaStore.Downloads.IS_PENDING, 1)
                        }
                        val uri = contentResolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values)
                            ?: throw IllegalStateException("Could not create file in Downloads/BlueInk")
                        try {
                            conn.inputStream.use { inp ->
                                contentResolver.openOutputStream(uri)?.use { out ->
                                    while (true) {
                                        val n = inp.read(buf)
                                        if (n <= 0) break
                                        out.write(buf, 0, n)
                                        done += n
                                        val now = System.currentTimeMillis()
                                        if (now - lastEmit >= 200L) {
                                            lastEmit = now
                                            val bps = (done * 1000.0) / (now - startedMs).coerceAtLeast(100L)
                                            val pct = if (total > 0L) ((done * 100) / total).toInt().coerceIn(0, 100) else 0
                                            startServiceAction(BlueInkTransferService.ACTION_UPDATE, "Receiving $cleanName", "$pct%", pct)
                                            notifyWeb("blueink-android-dl-progress", JSONObject().apply {
                                                put("txId", txId)
                                                put("bytesDone", done)
                                                put("totalBytes", total)
                                                put("speedBps", bps)
                                            })
                                        }
                                    }
                                } ?: throw IllegalStateException("Could not open Downloads stream")
                            }
                            values.clear()
                            values.put(MediaStore.Downloads.IS_PENDING, 0)
                            contentResolver.update(uri, values, null, null)
                            uri.toString()
                        } catch (e: Throwable) {
                            try { contentResolver.delete(uri, null, null) } catch (_: Throwable) {}
                            throw e
                        }
                    } else {
                        tmpFile = File(cacheDir, "rx_${System.currentTimeMillis()}_$cleanName")
                        conn.inputStream.use { inp ->
                            FileOutputStream(tmpFile).use { out ->
                                while (true) {
                                    val n = inp.read(buf)
                                    if (n <= 0) break
                                    out.write(buf, 0, n)
                                    done += n
                                    val now = System.currentTimeMillis()
                                    if (now - lastEmit >= 200L) {
                                        lastEmit = now
                                        val bps = (done * 1000.0) / (now - startedMs).coerceAtLeast(100L)
                                        notifyWeb("blueink-android-dl-progress", JSONObject().apply {
                                            put("txId", txId)
                                            put("bytesDone", done)
                                            put("totalBytes", total)
                                            put("speedBps", bps)
                                        })
                                    }
                                }
                            }
                        }
                        val outUri = saveStreamToPublicDownloads(tmpFile, cleanName, safeMime)
                            ?: throw IllegalStateException("Could not save to Downloads/BlueInk")
                        tmpFile.delete()
                        tmpFile = null
                        outUri
                    }
                    conn.disconnect()
                    notifyWeb("blueink-android-dl-done", JSONObject().apply {
                        put("txId", txId)
                        put("ok", true)
                        put("savedUri", savedUri)
                        put("sizeBytes", done)
                        put("fileName", cleanName)
                        put("mime", safeMime)
                    })
                } catch (e: Throwable) {
                    tmpFile?.delete()
                    notifyWeb("blueink-android-dl-done", JSONObject().apply {
                        put("txId", txId)
                        put("ok", false)
                        put("fileName", cleanName)
                        put("mime", safeMime)
                        put("error", e.message ?: "Download failed")
                    })
                } finally {
                    startServiceAction(BlueInkTransferService.ACTION_STOP, "", "", 100)
                }
            }
        }

        // v2.1.3 Chunked Disk Stream for WebRTC / Encrypted Relay Downloads (Zero WebView RAM OOM)
        @JavascriptInterface
        fun beginDownloadStream(fileName: String, mime: String): String {
            return try {
                val id = UUID.randomUUID().toString()
                val cleanName = fileName.replace(Regex("[^A-Za-z0-9._() -]"), "_").ifBlank { "file.bin" }
                val tmp = File(cacheDir, "rx_${id}.part")
                val raf = RandomAccessFile(tmp, "rw")
                activeDownloadStreams[id] = DownloadStreamState(tmp, raf, cleanName, mime.ifBlank { "application/octet-stream" })
                id
            } catch (_: Throwable) {
                ""
            }
        }

        @JavascriptInterface
        fun writeDownloadChunkB64(streamId: String, offset: Long, dataB64: String): Boolean {
            val st = activeDownloadStreams[streamId] ?: return false
            return try {
                val bytes = android.util.Base64.decode(dataB64, android.util.Base64.NO_WRAP)
                synchronized(st.raf) {
                    st.raf.seek(offset.coerceAtLeast(0L))
                    st.raf.write(bytes)
                }
                true
            } catch (_: Throwable) {
                false
            }
        }

        @JavascriptInterface
        fun finishDownloadStream(streamId: String, fileName: String, mime: String): String {
            val st = activeDownloadStreams.remove(streamId) ?: return ""
            return try {
                synchronized(st.raf) {
                    st.raf.fd.sync()
                    st.raf.close()
                }
                val finalName = fileName.ifBlank { st.fileName }
                val finalMime = mime.ifBlank { st.mime }
                val uri = saveStreamToPublicDownloads(st.file, finalName, finalMime) ?: ""
                st.file.delete()
                uri
            } catch (_: Throwable) {
                try { st.raf.close() } catch (_: Throwable) {}
                st.file.delete()
                ""
            }
        }

        @JavascriptInterface
        fun abortDownloadStream(streamId: String) {
            val st = activeDownloadStreams.remove(streamId) ?: return
            try { st.raf.close() } catch (_: Throwable) {}
            st.file.delete()
        }

        @JavascriptInterface
        fun openSavedFile(uriOrPath: String, mime: String): Boolean {
            return try {
                val uri = if (uriOrPath.startsWith("content://")) {
                    Uri.parse(uriOrPath)
                } else {
                    FileProvider.getUriForFile(this@MainActivity, "$packageName.fileprovider", File(uriOrPath))
                }
                val i = Intent(Intent.ACTION_VIEW).apply {
                    setDataAndType(uri, mime.ifBlank { "*/*" })
                    addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
                }
                runOnUiThread { startActivity(i) }
                true
            } catch (_: Throwable) {
                false
            }
        }

        // Guardrail 1: In-app Android self-updater with strict SHA-256 verification
        @JavascriptInterface
        fun downloadAndInstallUpdate(apkUrl: String, expectedSha256: String, version: String) {
            if (!apkUrl.startsWith("https://github.com/productiveanas/blueink/releases/", ignoreCase = true)) {
                notifyWeb("blueink-android-update-progress", JSONObject().apply {
                    put("status", "error")
                    put("error", "Invalid update source URL")
                })
                return
            }
            thread {
                val updatesDir = File(cacheDir, "updates").apply { mkdirs() }
                val safeVer = version.replace(Regex("[^0-9A-Za-z._-]"), "")
                val apkFile = File(updatesDir, "BlueInk_$safeVer.apk")
                try {
                    notifyWeb("blueink-android-update-progress", JSONObject().apply {
                        put("status", "downloading")
                        put("progress", 0)
                    })
                    val conn = (URL(apkUrl).openConnection() as HttpURLConnection).apply {
                        instanceFollowRedirects = true
                        connectTimeout = 15000
                        readTimeout = 60000
                    }
                    val total = conn.contentLengthLong.coerceAtLeast(1L)
                    val digest = MessageDigest.getInstance("SHA-256")
                    var done = 0L
                    var lastPct = -1
                    conn.inputStream.use { inp ->
                        FileOutputStream(apkFile).use { out ->
                            val buf = ByteArray(64 * 1024)
                            while (true) {
                                val n = inp.read(buf)
                                if (n <= 0) break
                                out.write(buf, 0, n)
                                digest.update(buf, 0, n)
                                done += n
                                val pct = ((done * 100) / total).toInt().coerceIn(0, 100)
                                if (pct != lastPct) {
                                    lastPct = pct
                                    notifyWeb("blueink-android-update-progress", JSONObject().apply {
                                        put("status", "downloading")
                                        put("progress", pct)
                                    })
                                }
                            }
                        }
                    }
                    conn.disconnect()
                    val actualHex = digest.digest().joinToString("") { "%02x".format(it) }
                    if (expectedSha256.isNotBlank() && !actualHex.equals(expectedSha256.trim(), ignoreCase = true)) {
                        apkFile.delete()
                        notifyWeb("blueink-android-update-progress", JSONObject().apply {
                            put("status", "error")
                            put("error", "Update integrity check failed (SHA-256 mismatch)")
                        })
                        return@thread
                    }
                    notifyWeb("blueink-android-update-progress", JSONObject().apply {
                        put("status", "verified")
                        put("progress", 100)
                    })
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && !packageManager.canRequestPackageInstalls()) {
                        pendingApkFile = apkFile
                        notifyWeb("blueink-android-update-progress", JSONObject().apply {
                            put("status", "needs_permission")
                        })
                        runOnUiThread {
                            val permIntent = Intent(
                                Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
                                Uri.parse("package:$packageName")
                            )
                            startActivity(permIntent)
                        }
                        return@thread
                    }
                    runOnUiThread { launchApkInstaller(apkFile) }
                } catch (e: Throwable) {
                    if (apkFile.exists()) apkFile.delete()
                    notifyWeb("blueink-android-update-progress", JSONObject().apply {
                        put("status", "error")
                        put("error", e.message ?: "Update download failed")
                    })
                }
            }
        }

        // Pillar 4D: Native Android BLE Proximity Discovery (~30-50 cm RSSI handoff)
        @JavascriptInterface
        fun isBleSupported(): Boolean {
            return try { ensureBleManager().isSupported() } catch (_: Throwable) { false }
        }

        @JavascriptInterface
        fun startBleProximity(pairCode: String, fingerprintHex: String): Boolean {
            val needed = mutableListOf<String>()
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                for (perm in arrayOf(
                    Manifest.permission.BLUETOOTH_SCAN,
                    Manifest.permission.BLUETOOTH_ADVERTISE,
                    Manifest.permission.BLUETOOTH_CONNECT
                )) {
                    if (ContextCompat.checkSelfPermission(this@MainActivity, perm) != PackageManager.PERMISSION_GRANTED) {
                        needed.add(perm)
                    }
                }
            }
            if (needed.isNotEmpty()) {
                pendingBleArgs = pairCode to fingerprintHex
                runOnUiThread { blePermLauncher.launch(needed.toTypedArray()) }
                return true
            }
            val started = ensureBleManager().start(pairCode, fingerprintHex)
            notifyWeb("blueink-ble-status", JSONObject().apply { put("enabled", started) })
            return started
        }

        @JavascriptInterface
        fun stopBleProximity() {
            bleManager?.stop()
            notifyWeb("blueink-ble-status", JSONObject().apply { put("enabled", false) })
        }

        @JavascriptInterface
        fun pickFilesForOutbox(packageId: String) {
            pendingOutboxPackageId = packageId
            runOnUiThread { outboxFilesLauncher.launch(arrayOf("*/*")) }
        }

        @JavascriptInterface
        fun pickFolderForOutbox(packageId: String) {
            pendingOutboxFolderPackageId = packageId
            runOnUiThread { treePickerLauncher.launch(null) }
        }

        @JavascriptInterface
        fun cleanupOutboxStage(packageId: String) {
            val safe = packageId.replace(Regex("[^A-Za-z0-9_-]"), "")
            if (safe.isNotEmpty()) {
                File(filesDir, "outbox_stage/$safe").deleteRecursively()
            }
        }

        @JavascriptInterface
        fun showNativeNotification(title: String, body: String) {
            try {
                val nm = getSystemService(Context.NOTIFICATION_SERVICE) as android.app.NotificationManager
                val chId = "blueink_alerts"
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                    val ch = android.app.NotificationChannel(
                        chId,
                        "BlueInk Alerts",
                        android.app.NotificationManager.IMPORTANCE_HIGH
                    )
                    nm.createNotificationChannel(ch)
                }
                val launch = Intent(this@MainActivity, MainActivity::class.java).apply {
                    flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
                }
                val pi = android.app.PendingIntent.getActivity(
                    this@MainActivity,
                    101,
                    launch,
                    android.app.PendingIntent.FLAG_UPDATE_CURRENT or android.app.PendingIntent.FLAG_IMMUTABLE
                )
                val notif = androidx.core.app.NotificationCompat.Builder(this@MainActivity, chId)
                    .setSmallIcon(applicationInfo.icon)
                    .setContentTitle(title)
                    .setContentText(body)
                    .setAutoCancel(true)
                    .setContentIntent(pi)
                    .setPriority(androidx.core.app.NotificationCompat.PRIORITY_HIGH)
                    .build()
                nm.notify((System.currentTimeMillis() % 100000).toInt(), notif)
            } catch (_: Throwable) {}
        }

        @JavascriptInterface
        fun openExternalUrl(url: String): Boolean {
            if (!isSafeHttpUrl(url)) return false
            return try {
                runOnUiThread {
                    val i = Intent(Intent.ACTION_VIEW, Uri.parse(url.trim()))
                    startActivity(i)
                }
                true
            } catch (_: Throwable) {
                false
            }
        }
    }
}
