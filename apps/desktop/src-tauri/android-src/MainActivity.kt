package dev.blueink.app

import android.Manifest
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.net.wifi.WifiManager
import android.os.Build
import android.os.Bundle
import android.provider.OpenableColumns
import android.webkit.JavascriptInterface
import android.webkit.WebView
import androidx.activity.result.contract.ActivityResultContracts
import androidx.core.content.ContextCompat
import androidx.documentfile.provider.DocumentFile
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.io.FileOutputStream
import java.net.HttpURLConnection
import java.net.URL
import java.net.URLEncoder
import java.util.concurrent.CopyOnWriteArrayList
import kotlin.concurrent.thread

class MainActivity : TauriActivity() {
    private var multicastLock: WifiManager.MulticastLock? = null
    private var webViewRef: WebView? = null
    private var pendingFolderDeviceId: String? = null
    private val pendingShared = CopyOnWriteArrayList<JSONObject>()

    private val notifPermLauncher = registerForActivityResult(
        ActivityResultContracts.RequestPermission()
    ) { /* proceed gracefully regardless of grant */ }

    private val treePickerLauncher = registerForActivityResult(
        ActivityResultContracts.OpenDocumentTree()
    ) { treeUri ->
        val devId = pendingFolderDeviceId
        pendingFolderDeviceId = null
        if (treeUri != null && !devId.isNullOrBlank()) {
            streamDocumentTreeToDaemon(treeUri, devId)
        } else {
            notifyWeb("blueink-android-folder-done", JSONObject().apply {
                put("ok", false)
                put("cancelled", true)
            })
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        requestNotificationsIfNeeded()
        handleShareIntent(intent)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        handleShareIntent(intent)
    }

    override fun onResume() {
        super.onResume()
        acquireMulticastLock()
    }

    override fun onPause() {
        releaseMulticastLock()
        super.onPause()
    }

    override fun onWebViewCreate(webView: WebView) {
        super.onWebViewCreate(webView)
        webViewRef = webView
        webView.addJavascriptInterface(BlueInkJsBridge(), "BlueInkAndroid")
        if (pendingShared.isNotEmpty()) {
            notifyWeb("blueink-android-share", JSONObject().put("count", pendingShared.size))
        }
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
                FileOutputStream(dest).use { out -> input.copyTo(out) }
            } ?: return
            pendingShared.add(JSONObject().apply {
                put("type", "file")
                put("path", dest.absolutePath)
                put("name", clean)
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

    private fun streamDocumentTreeToDaemon(treeUri: Uri, deviceId: String) {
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

            startServiceAction(BlueInkTransferService.ACTION_START, "Sending $rootName", "0 of ${files.size} files", 0)
            var sent = 0
            try {
                for ((doc, relPath) in files) {
                    val pct = (sent * 100) / files.size
                    startServiceAction(
                        BlueInkTransferService.ACTION_UPDATE,
                        "Sending $rootName",
                        "${sent + 1} of ${files.size}: ${doc.name}",
                        pct
                    )
                    val encodedRel = URLEncoder.encode(relPath, "UTF-8")
                    val encodedName = URLEncoder.encode(doc.name ?: "file", "UTF-8")
                    val endpoint = "http://127.0.0.1:4310/api/devices/${URLEncoder.encode(deviceId, "UTF-8")}/send?name=$encodedName&relPath=$encodedRel"
                    val conn = (URL(endpoint).openConnection() as HttpURLConnection).apply {
                        requestMethod = "POST"
                        doOutput = true
                        setChunkedStreamingMode(64 * 1024)
                        setRequestProperty("Content-Type", doc.type ?: "application/octet-stream")
                        connectTimeout = 10000
                        readTimeout = 30000
                    }
                    contentResolver.openInputStream(doc.uri)?.use { input ->
                        conn.outputStream.use { output -> input.copyTo(output, 64 * 1024) }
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
        fun pickFolderAndSend(deviceId: String) {
            pendingFolderDeviceId = deviceId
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
