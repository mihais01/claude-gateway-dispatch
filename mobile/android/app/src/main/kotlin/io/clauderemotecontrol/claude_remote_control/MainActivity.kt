package io.clauderemotecontrol.claude_remote_control

import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.Intent
import android.net.Uri
import android.provider.OpenableColumns
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel
import java.io.File
import java.util.UUID

class MainActivity : FlutterActivity() {
    companion object {
        private const val CHANNEL = "claude_remote_control/files"
        private const val LINK_CHANNEL = "claude_remote_control/links"
        private const val REQUEST_PICK = 4101
        private const val REQUEST_SAVE = 4102
        private const val MAX_PICK_BYTES = 25 * 1024 * 1024
    }

    private var pendingPickResult: MethodChannel.Result? = null
    private var pendingSaveResult: MethodChannel.Result? = null
    private var pendingSaveBytes: ByteArray? = null

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        MethodChannel(flutterEngine.dartExecutor.binaryMessenger, CHANNEL)
            .setMethodCallHandler { call, result ->
                when (call.method) {
                    "pick" -> {
                        if (pendingPickResult != null || pendingSaveResult != null) {
                            result.error("busy", "Another file operation is in progress", null)
                            return@setMethodCallHandler
                        }
                        val imagesOnly = call.argument<Boolean>("imagesOnly") ?: false
                        val intent = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
                            addCategory(Intent.CATEGORY_OPENABLE)
                            type = if (imagesOnly) "image/*" else "*/*"
                            putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true)
                        }
                        pendingPickResult = result
                        try {
                            @Suppress("DEPRECATION")
                            startActivityForResult(intent, REQUEST_PICK)
                        } catch (error: Exception) {
                            pendingPickResult = null
                            result.error("pick_failed", error.message ?: "Unable to open picker", null)
                        }
                    }
                    "saveBytes" -> {
                        if (pendingPickResult != null || pendingSaveResult != null) {
                            result.error("busy", "Another file operation is in progress", null)
                            return@setMethodCallHandler
                        }
                        val name = call.argument<String>("name") ?: "file"
                        val mime = (call.argument<String>("mime") ?: "")
                            .substringBefore(';')
                            .trim()
                            .takeIf { it.isNotBlank() }
                            ?: "application/octet-stream"
                        val bytes = call.argument<ByteArray>("bytes")
                        if (bytes == null) {
                            result.error("invalid_args", "Missing bytes", null)
                            return@setMethodCallHandler
                        }
                        val intent = Intent(Intent.ACTION_CREATE_DOCUMENT).apply {
                            addCategory(Intent.CATEGORY_OPENABLE)
                            type = mime
                            putExtra(Intent.EXTRA_TITLE, sanitizeName(name))
                        }
                        pendingSaveBytes = bytes
                        pendingSaveResult = result
                        try {
                            @Suppress("DEPRECATION")
                            startActivityForResult(intent, REQUEST_SAVE)
                        } catch (error: Exception) {
                            pendingSaveBytes = null
                            pendingSaveResult = null
                            result.error("save_failed", error.message ?: "Unable to open save dialog", null)
                        }
                    }
                    else -> result.notImplemented()
                }
            }
        MethodChannel(flutterEngine.dartExecutor.binaryMessenger, LINK_CHANNEL)
            .setMethodCallHandler { call, result ->
                if (call.method != "openUrl") {
                    result.notImplemented()
                    return@setMethodCallHandler
                }
                openExternalUrl(call.argument<String>("url"), result)
            }
    }

    private fun openExternalUrl(raw: String?, result: MethodChannel.Result) {
        val value = raw?.trim().orEmpty()
        val uri = try {
            Uri.parse(value)
        } catch (_: Exception) {
            null
        }
        val safeText = value.isNotEmpty() &&
            value.length <= 4096 &&
            value.none { it.code < 0x20 || it.code == 0x7F }
        val scheme = uri?.scheme?.lowercase()
        val allowed = safeText && uri != null && when (scheme) {
            "http", "https" -> !uri.host.isNullOrBlank()
            "mailto" -> !uri.schemeSpecificPart.isNullOrBlank()
            else -> false
        }
        if (!allowed) {
            result.error("unsupported_url", "Unsupported link", null)
            return
        }
        try {
            val intent = Intent(Intent.ACTION_VIEW, uri)
            if (scheme == "http" || scheme == "https") {
                intent.addCategory(Intent.CATEGORY_BROWSABLE)
            }
            startActivity(intent)
            result.success(true)
        } catch (_: ActivityNotFoundException) {
            result.success(false)
        } catch (error: Exception) {
            result.error("open_failed", error.message ?: "Unable to open link", null)
        }
    }

    @Deprecated("Deprecated in Java")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode == REQUEST_PICK) {
            val result = pendingPickResult ?: return
            pendingPickResult = null
            if (resultCode != Activity.RESULT_OK || data == null) {
                result.success(emptyList<Map<String, Any>>())
                return
            }
            try {
                result.success(copyPickedUris(data))
            } catch (error: Exception) {
                result.error("pick_failed", error.message ?: "Unable to read picked file", null)
            }
        } else if (requestCode == REQUEST_SAVE) {
            val result = pendingSaveResult ?: return
            val bytes = pendingSaveBytes
            pendingSaveResult = null
            pendingSaveBytes = null
            if (resultCode != Activity.RESULT_OK || data?.data == null || bytes == null) {
                result.success(false)
                return
            }
            try {
                contentResolver.openOutputStream(data.data!!)?.use { it.write(bytes) }
                    ?: throw IllegalStateException("Cannot open output")
                result.success(true)
            } catch (error: Exception) {
                result.error("save_failed", error.message ?: "Unable to save file", null)
            }
        }
    }

    private fun copyPickedUris(data: Intent): List<Map<String, Any>> {
        val uris = ArrayList<Uri>()
        val clip = data.clipData
        if (clip != null) {
            for (index in 0 until clip.itemCount) {
                uris.add(clip.getItemAt(index).uri)
            }
        } else {
            data.data?.let { uris.add(it) }
        }
        val out = ArrayList<Map<String, Any>>()
        val dir = File(cacheDir, "picked").apply { mkdirs() }
        for (uri in uris) {
            val name = sanitizeName(queryName(uri) ?: "file")
            val mime = contentResolver.getType(uri) ?: "application/octet-stream"
            val target = File(dir, UUID.randomUUID().toString() + "_" + name)
            var total = 0L
            try {
                contentResolver.openInputStream(uri)?.use { input ->
                    target.outputStream().use { output ->
                        val buffer = ByteArray(64 * 1024)
                        while (true) {
                            val read = input.read(buffer)
                            if (read < 0) break
                            total += read
                            if (total > MAX_PICK_BYTES) {
                                throw IllegalStateException("File exceeds 25 MiB limit")
                            }
                            output.write(buffer, 0, read)
                        }
                    }
                } ?: throw IllegalStateException("Cannot read picked file")
            } catch (error: Exception) {
                target.delete()
                throw error
            }
            out.add(
                mapOf(
                    "path" to target.absolutePath,
                    "name" to name,
                    "mime" to mime,
                    "size" to total,
                )
            )
        }
        return out
    }

    private fun queryName(uri: Uri): String? {
        contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { cursor ->
            if (cursor.moveToFirst()) {
                val index = cursor.getColumnIndex(OpenableColumns.DISPLAY_NAME)
                if (index >= 0) return cursor.getString(index)
            }
        }
        return uri.lastPathSegment
    }

    private fun sanitizeName(raw: String): String {
        val base = raw.substringAfterLast('/').substringAfterLast('\\')
        val cleaned = base.filter { !it.isISOControl() && it != '\u0000' }.trim()
        return (if (cleaned.isEmpty()) "file" else cleaned).take(120)
    }
}
