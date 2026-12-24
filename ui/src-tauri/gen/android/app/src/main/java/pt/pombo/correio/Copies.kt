package pt.pombo.correio

import android.content.ContentValues
import android.content.Context
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.os.FileObserver
import android.provider.DocumentsContract
import android.provider.MediaStore
import android.provider.OpenableColumns
import android.webkit.MimeTypeMap
import androidx.annotation.RequiresApi
import org.json.JSONObject
import java.io.File
import java.io.FileInputStream
import java.io.FileOutputStream
import java.util.concurrent.Executors

class Copies(private val context: Context) {
    private val folder = File(context.applicationInfo.dataDir, "copies").apply { mkdirs() }
    private val resolver = context.contentResolver
    private val worker = Executors.newSingleThreadExecutor()
    private val observer = object : FileObserver(folder.path, MOVED_TO) {
        override fun onEvent(event: Int, path: String?) {
            if (path != null && path.endsWith(".json")) worker.execute { take(File(folder, path)) }
        }
    }

    fun start() = observer.startWatching()

    fun stop() = observer.stopWatching()

    private fun take(asked: File) {
        val text = try { asked.readText() } catch (_: Throwable) { return }
        if (!asked.delete()) return
        val answer = try {
            JSONObject().put("copied", copy(JSONObject(text)))
        } catch (e: Throwable) {
            JSONObject().put("failed", e.message ?: e.toString())
        }
        val unfinished = File(folder, asked.name + ".unfinished")
        unfinished.writeText(answer.toString())
        unfinished.renameTo(File(folder, asked.name.removeSuffix(".json") + ".answer"))
    }

    private fun copy(request: JSONObject): JSONObject {
        check(Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) { "this Android needs the app open" }
        val source = File(request.getString("path"))
        val chosen = if (request.has("folder")) {
            try { toChosen(source, Uri.parse(request.getString("folder"))) } catch (_: Exception) { null }
        } else null
        val uri = chosen ?: toDownloads(source)
        return JSONObject().put("uri", uri.toString()).put("name", nameOf(uri) ?: source.name).put("in_folder", chosen != null)
    }

    private fun toChosen(source: File, parent: Uri): Uri {
        val uri = checkNotNull(DocumentsContract.createDocument(resolver, parent, typeOf(source), source.name)) { "the folder took no file" }
        return orRemoved({ DocumentsContract.deleteDocument(resolver, uri) }) { fill(source, uri); uri }
    }

    @RequiresApi(Build.VERSION_CODES.R)
    private fun toDownloads(source: File): Uri {
        val entry = ContentValues().apply {
            put(MediaStore.MediaColumns.DISPLAY_NAME, source.name)
            put(MediaStore.MediaColumns.MIME_TYPE, typeOf(source))
            put(MediaStore.MediaColumns.RELATIVE_PATH, Environment.DIRECTORY_DOWNLOADS + "/")
            put(MediaStore.MediaColumns.IS_PENDING, 1)
        }
        val uri = checkNotNull(resolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, entry)) { "Downloads took no file" }
        return orRemoved({ resolver.delete(uri, null, null) }) {
            fill(source, uri)
            val whole = ContentValues().apply { put(MediaStore.MediaColumns.IS_PENDING, 0) }
            check(resolver.update(uri, whole, null, null) == 1) { "Downloads did not show the file" }
            uri
        }
    }

    private fun orRemoved(remove: () -> Unit, work: () -> Uri): Uri = try {
        work()
    } catch (e: Throwable) {
        try { remove() } catch (_: Throwable) {}
        throw e
    }

    private fun fill(source: File, uri: Uri) {
        checkNotNull(resolver.openFileDescriptor(uri, "rw")) { "the new file did not open" }.use { target ->
            FileInputStream(source).use { from ->
                val copied = from.copyTo(FileOutputStream(target.fileDescriptor), 1 shl 20)
                check(copied == source.length()) { "$copied of ${source.length()} bytes were copied" }
            }
            File("/proc/self/fd/${target.fd}").setLastModified(source.lastModified())
            target.fileDescriptor.sync()
        }
    }

    private fun typeOf(source: File): String =
        MimeTypeMap.getSingleton().getMimeTypeFromExtension(source.extension.lowercase()) ?: "application/octet-stream"

    private fun nameOf(uri: Uri): String? =
        resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { if (it.moveToFirst()) it.getString(0) else null }
}
