package dev.fileconv.converter_app

import android.annotation.TargetApi
import android.content.ContentValues
import android.os.Build
import android.os.Environment
import android.os.Handler
import android.os.Looper
import android.provider.MediaStore
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel
import java.io.File

class MainActivity : FlutterActivity() {
    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        MethodChannel(flutterEngine.dartExecutor.binaryMessenger, "dev.fileconv/exporter")
            .setMethodCallHandler { call, result ->
                if (call.method != "saveToDownloads") {
                    result.notImplemented()
                    return@setMethodCallHandler
                }
                val path = call.argument<String>("path")
                val name = call.argument<String>("name")
                if (path == null || name == null) {
                    result.error("bad_args", "path and name are required", null)
                    return@setMethodCallHandler
                }
                val mime = call.argument<String>("mime") ?: "application/octet-stream"
                val folder = call.argument<String>("folder") ?: "FileConverter"
                val main = Handler(Looper.getMainLooper())
                Thread {
                    try {
                        val where = saveToDownloads(File(path), name, mime, folder)
                        main.post { result.success(where) }
                    } catch (e: Exception) {
                        main.post { result.error("save_failed", e.message ?: e.toString(), null) }
                    }
                }.start()
            }
    }

    /** Copies [src] into Download/[folder] using MediaStore (no permission needed on Android 10+). */
    @TargetApi(Build.VERSION_CODES.Q)
    private fun saveToDownloadsQ(src: File, name: String, mime: String, folder: String): String {
        val resolver = applicationContext.contentResolver
        val relative = Environment.DIRECTORY_DOWNLOADS + "/" + folder
        val values = ContentValues().apply {
            put(MediaStore.MediaColumns.DISPLAY_NAME, name)
            put(MediaStore.MediaColumns.MIME_TYPE, mime)
            put(MediaStore.MediaColumns.RELATIVE_PATH, relative)
            put(MediaStore.MediaColumns.IS_PENDING, 1)
        }
        val uri = resolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values)
            ?: throw IllegalStateException("MediaStore refused to create the file")
        try {
            val out = resolver.openOutputStream(uri) ?: throw IllegalStateException("cannot open the target file")
            out.use { o -> src.inputStream().use { it.copyTo(o) } }
            values.clear()
            values.put(MediaStore.MediaColumns.IS_PENDING, 0)
            resolver.update(uri, values, null, null)
        } catch (e: Exception) {
            resolver.delete(uri, null, null)
            throw e
        }
        return relative + "/" + name
    }

    private fun saveToDownloads(src: File, name: String, mime: String, folder: String): String {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) {
            throw IllegalStateException("Saving to Downloads needs Android 10 or newer")
        }
        return saveToDownloadsQ(src, name, mime, folder)
    }
}
