package lf2.shell

import android.app.Activity
import android.app.AlertDialog
import android.content.Context
import android.content.Intent
import android.os.Bundle
import android.text.format.Formatter
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.view.ViewGroup.LayoutParams.MATCH_PARENT
import android.view.ViewGroup.LayoutParams.WRAP_CONTENT
import android.widget.Button
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import java.io.IOException
import kotlin.concurrent.thread

/** All editions that there are, in the order in which one is asked to choose. */
private val LABELS = linkedMapOf(
    "vanilla" to R.string.edition_vanilla,
    "ver1" to R.string.edition_ver1,
    "ver2" to R.string.edition_ver2,
    "ver3" to R.string.edition_ver3,
    "ntsd" to R.string.edition_ntsd,
)

/** Unpacks the files of the game, asks what to play if there is a choice, and starts it. */
class StartActivity : Activity() {
    private lateinit var files: GameFiles

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        if (!isTaskRoot) {
            // The game is there already, below this.
            finish()
            return
        }
        files = GameFiles(this)
        if (files.areThere) choose() else unpack()
    }

    private fun unpack() {
        val progress = text("")
        show(progress)
        thread(name = "unpack") {
            val problem = try {
                files.unpack { percent ->
                    runOnUiThread { progress.text = getString(R.string.unpacking, percent) }
                }
                null
            } catch (err: IOException) {
                err
            }
            runOnUiThread {
                when {
                    isDestroyed -> {}
                    problem == null -> choose()
                    else -> tellThatItFailed(problem)
                }
            }
        }
    }

    private fun tellThatItFailed(problem: IOException) {
        val free = Formatter.formatShortFileSize(this, filesDir.usableSpace)
        AlertDialog.Builder(this)
            .setTitle(R.string.unpacking_failed)
            .setMessage(getString(R.string.unpacking_failed_because, free, problem.message))
            .setPositiveButton(R.string.again) { _, _ -> unpack() }
            .setNegativeButton(R.string.close) { _, _ -> finish() }
            .setCancelable(false)
            .show()
    }

    private fun choose() {
        val own = files.editions
        val borrowed = files.borrowed - own.toSet()
        val choices = LABELS.keys.filter { it in own } + LABELS.keys.filter { it in borrowed }
        if (choices.size < 2) {
            // Without any the game itself says what is missing.
            play(choices.firstOrNull() ?: "ver1")
            return
        }
        val list = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            gravity = Gravity.CENTER_HORIZONTAL
            addView(text(getString(R.string.choose)))
        }
        val last = getPreferences(Context.MODE_PRIVATE).getString("edition", null)
        for (edition in choices) {
            val label = getString(LABELS.getValue(edition))
            val button = Button(this).apply {
                text = if (edition in own) label else getString(R.string.borrowed, label)
                isAllCaps = false
                setOnClickListener {
                    getPreferences(Context.MODE_PRIVATE).edit().putString("edition", edition).apply()
                    play(edition)
                }
            }
            list.addView(button, LinearLayout.LayoutParams(dp(320), WRAP_CONTENT))
            // For who plays with a gamepad or a keyboard.
            if (edition == last) button.requestFocus()
        }
        show(ScrollView(this).apply { addView(list) })
    }

    private fun play(edition: String) {
        startActivity(Intent(this, PlayActivity::class.java).putExtra(EDITION, edition))
        finish()
    }

    private fun show(view: View) {
        val frame = FrameLayout(this).apply { fitsSystemWindows = true }
        frame.addView(view, FrameLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT, Gravity.CENTER))
        setContentView(frame)
    }

    private fun text(text: String) = TextView(this).apply {
        this.text = text
        gravity = Gravity.CENTER
        setTextSize(TypedValue.COMPLEX_UNIT_SP, 18f)
        setPadding(0, dp(12), 0, dp(12))
    }

    private fun dp(length: Int) = (length * resources.displayMetrics.density).toInt()

    internal companion object {
        const val EDITION = "edition"
    }
}
