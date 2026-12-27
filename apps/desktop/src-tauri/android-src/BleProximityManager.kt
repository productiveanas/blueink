package dev.blueink.app

import android.annotation.SuppressLint
import android.bluetooth.BluetoothAdapter
import android.bluetooth.BluetoothManager
import android.bluetooth.le.AdvertiseCallback
import android.bluetooth.le.AdvertiseData
import android.bluetooth.le.AdvertiseSettings
import android.bluetooth.le.BluetoothLeAdvertiser
import android.bluetooth.le.BluetoothLeScanner
import android.bluetooth.le.ScanCallback
import android.bluetooth.le.ScanFilter
import android.bluetooth.le.ScanResult
import android.bluetooth.le.ScanSettings
import android.content.Context
import android.os.ParcelUuid
import java.util.UUID

/**
 * Native Android BLE Proximity Discovery (~30-50 cm close-range RSSI handoff).
 * Broadcasts and scans strictly for the canonical BlueInk 128-bit Service UUID with a
 * compact 16-byte payload: magic [0xB1, 0xEC] | ver=1 | 6-digit code | 7-byte fingerprint prefix.
 */
class BleProximityManager(
    private val context: Context,
    private val onNearby: (fingerprintHex: String, pairCode: String, rssiDbm: Int, closeRange: Boolean) -> Unit
) {
    companion object {
        val SERVICE_UUID: UUID = UUID.fromString("0000b1e1-0000-1000-8000-00805f9b34fb")
        const val CLOSE_RSSI_DBM = -58
        private const val MAGIC_0: Byte = 0xB1.toByte()
        private const val MAGIC_1: Byte = 0xEC.toByte()
    }

    private var advertiser: BluetoothLeAdvertiser? = null
    private var scanner: BluetoothLeScanner? = null
    private var running = false
    private val lastEmitMs = HashMap<String, Long>()

    private val advertiseCb = object : AdvertiseCallback() {}

    private val scanCb = object : ScanCallback() {
        override fun onScanResult(callbackType: Int, result: ScanResult?) {
            val res = result ?: return
            val record = res.scanRecord ?: return
            val raw = record.getServiceData(ParcelUuid(SERVICE_UUID)) ?: return
            if (raw.size < 16 || raw[0] != MAGIC_0 || raw[1] != MAGIC_1 || raw[2] != 1.toByte()) return
            val codeBytes = raw.copyOfRange(3, 9).filter { it != 0.toByte() }.toByteArray()
            val code = String(codeBytes, Charsets.US_ASCII)
            if (code.length != 6 || !code.all { it.isDigit() }) return
            val fpHex = raw.copyOfRange(9, 16).joinToString("") { "%02x".format(it) }
            val now = System.currentTimeMillis()
            val prev = lastEmitMs[fpHex] ?: 0L
            if (now - prev < 1500L) return
            lastEmitMs[fpHex] = now
            val rssi = res.rssi
            onNearby(fpHex, code, rssi, rssi >= CLOSE_RSSI_DBM)
        }
    }

    private fun adapter(): BluetoothAdapter? {
        val bm = context.getSystemService(Context.BLUETOOTH_SERVICE) as? BluetoothManager
        return bm?.adapter
    }

    fun isSupported(): Boolean {
        val a = adapter() ?: return false
        return a.isEnabled && a.bluetoothLeScanner != null && a.bluetoothLeAdvertiser != null
    }

    private fun encodeBeacon(pairCode: String, fingerprintHex: String): ByteArray {
        val out = ByteArray(16)
        out[0] = MAGIC_0
        out[1] = MAGIC_1
        out[2] = 1
        val digits = pairCode.filter { it.isDigit() }.take(6).toByteArray(Charsets.US_ASCII)
        System.arraycopy(digits, 0, out, 3, digits.size)
        val cleanFp = fingerprintHex.trim().lowercase()
        val pairs = cleanFp.chunked(2).take(7)
        for ((idx, hexPair) in pairs.withIndex()) {
            if (hexPair.length == 2) {
                out[9 + idx] = hexPair.toInt(16).toByte()
            }
        }
        return out
    }

    @SuppressLint("MissingPermission")
    fun start(pairCode: String, fingerprintHex: String): Boolean {
        val a = adapter() ?: return false
        if (!a.isEnabled) return false
        stop()
        return try {
            val payload = encodeBeacon(pairCode, fingerprintHex)
            val svcUuid = ParcelUuid(SERVICE_UUID)
            advertiser = a.bluetoothLeAdvertiser
            advertiser?.startAdvertising(
                AdvertiseSettings.Builder()
                    .setAdvertiseMode(AdvertiseSettings.ADVERTISE_MODE_LOW_LATENCY)
                    .setTxPowerLevel(AdvertiseSettings.ADVERTISE_TX_POWER_LOW)
                    .setConnectable(false)
                    .build(),
                AdvertiseData.Builder()
                    .setIncludeDeviceName(false)
                    .addServiceUuid(svcUuid)
                    .addServiceData(svcUuid, payload)
                    .build(),
                advertiseCb
            )
            scanner = a.bluetoothLeScanner
            val filter = ScanFilter.Builder().setServiceUuid(svcUuid).build()
            val settings = ScanSettings.Builder()
                .setScanMode(ScanSettings.SCAN_MODE_LOW_LATENCY)
                .build()
            scanner?.startScan(listOf(filter), settings, scanCb)
            running = true
            true
        } catch (_: Throwable) {
            false
        }
    }

    @SuppressLint("MissingPermission")
    fun stop() {
        if (!running) return
        running = false
        try { advertiser?.stopAdvertising(advertiseCb) } catch (_: Throwable) {}
        try { scanner?.stopScan(scanCb) } catch (_: Throwable) {}
        advertiser = null
        scanner = null
    }
}
