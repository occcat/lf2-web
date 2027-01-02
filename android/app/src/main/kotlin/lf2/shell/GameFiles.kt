package lf2.shell

import android.content.Context
import java.io.File
import java.io.FilterInputStream
import java.io.IOException
import java.io.InputStream
import java.util.zip.ZipInputStream

/**
 * The files of the game. They travel inside the app as one archive, and the game reads them from a
 * folder. The name of the archive changes with what is in it, so an update of the app that brings the
 * same files does not unpack them again.
 */
internal class GameFiles(private val context: Context) {
    private val archive = context.assets.list("game").orEmpty().firstOrNull { it.endsWith(".zip") }
    private val name = "game-" + archive.orEmpty().removeSuffix(".zip")

    val folder = File(context.filesDir, name)

    /** The folder gets its name when everything is in it. */
    val areThere get() = folder.isDirectory

    /** The editions that one can play with them, by the names that the game has for them. */
    val editions get() = editionsIn(folder)

    /** Those that other players gave in an online room. See `Places` in `crates/lf2-android`. */
    val borrowed get() = editionsIn(File(context.filesDir, "borrowed"))

    private fun editionsIn(folder: File) =
        File(folder, "manifests").list().orEmpty()
            .filter { it.endsWith(".json") }
            .map { it.removeSuffix(".json") }

    /** Tells [report] from time to time how far it is, from 0 to 100. */
    fun unpack(report: (Int) -> Unit) = synchronized(lock) {
        if (areThere) return
        val files = context.filesDir
        // What is left of an earlier version, or of a start that was interrupted.
        files.listFiles().orEmpty().filter { it.name.startsWith("game-") }.forEach { it.deleteRecursively() }
        val partial = File(files, "$name.partial")
        val source = "game/${archive ?: throw IOException("there are no game files in the app")}"
        val length = context.assets.openFd(source).use { it.length }
        var shown = -1
        val counted = Counted(context.assets.open(source)) { read ->
            val percent = (read * 100 / length).toInt().coerceAtMost(100)
            if (percent != shown) {
                shown = percent
                report(percent)
            }
        }
        ZipInputStream(counted.buffered(1 shl 16)).use { zip ->
            while (true) {
                val entry = zip.nextEntry ?: break
                val target = File(partial, entry.name)
                if (!target.canonicalPath.startsWith(partial.canonicalPath + File.separator)) {
                    throw IOException("${entry.name} does not belong here")
                }
                target.parentFile?.mkdirs()
                target.outputStream().use { zip.copyTo(it, 1 shl 16) }
            }
        }
        if (!partial.renameTo(folder)) throw IOException("the game files cannot be put in place")
    }

    private companion object {
        val lock = Any()
    }
}

/** Tells how much has been read. */
private class Counted(source: InputStream, private val report: (Long) -> Unit) :
    FilterInputStream(source) {
    private var read = 0L

    private fun count(bytes: Int): Int {
        if (bytes > 0) {
            read += bytes
            report(read)
        }
        return bytes
    }

    override fun read() = super.read().also { if (it >= 0) count(1) }

    override fun read(into: ByteArray, from: Int, length: Int) = count(super.read(into, from, length))
}
