package lf2.shell

import android.app.AlertDialog
import android.os.Build
import android.os.Bundle
import android.os.Process
import android.text.InputType
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.WindowManager
import android.view.inputmethod.EditorInfo
import android.widget.EditText
import androidx.activity.addCallback
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import com.google.androidgamesdk.GameActivity

/**
 * Runs the game, which is `android_main` in `crates/lf2-android`. Does what the game cannot do by
 * itself: the whole screen, the Back key, gamepads and typing.
 */
class PlayActivity : GameActivity() {
    private val pads by lazy { Pads(this) }

    override fun onCreate(savedInstanceState: Bundle?) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            window.attributes = window.attributes.apply {
                layoutInDisplayCutoutMode =
                    WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES
            }
        }
        val files = GameFiles(this)
        // They are there, unless the system brings this back after an update of the app.
        files.unpack {}
        val edition = intent.getStringExtra(StartActivity.EDITION).orEmpty()
        Native.choose(edition, files.folder.path, filesDir.path, cacheDir.path)
        super.onCreate(savedInstanceState)
        // With a gamepad or a keyboard, the system would paint the whole game a little white.
        mSurfaceView.defaultFocusHighlightEnabled = false
        fillScreen()
        // Without this, Back would end the activity while the game runs on.
        onBackPressedDispatcher.addCallback(this) {
            if (!Native.back()) moveTaskToBack(true)
        }
        pads.start()
    }

    override fun onDestroy() {
        // `GameActivity` would wait here for the game, which does not end by itself, and there can be
        // only one game in the life of a process.
        Process.killProcess(Process.myPid())
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (hasFocus) fillScreen()
    }

    private fun fillScreen() {
        WindowCompat.setDecorFitsSystemWindows(window, false)
        WindowInsetsControllerCompat(window, window.decorView).apply {
            hide(WindowInsetsCompat.Type.systemBars())
            systemBarsBehavior =
                WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        }
    }

    override fun dispatchKeyEvent(event: KeyEvent) =
        pads.take(event) || super.dispatchKeyEvent(event)

    override fun dispatchGenericMotionEvent(event: MotionEvent) =
        pads.take(event) || super.dispatchGenericMotionEvent(event)

    /** Called by the game, from its own thread. */
    @Suppress("unused")
    fun askForText() = runOnUiThread {
        if (isFinishing) return@runOnUiThread
        val input = EditText(this).apply {
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_URI
            // Otherwise the keyboard covers the whole game in this orientation.
            imeOptions = EditorInfo.IME_ACTION_DONE or EditorInfo.IME_FLAG_NO_EXTRACT_UI
            isSingleLine = true
        }
        val dialog = AlertDialog.Builder(this)
            .setTitle(R.string.type)
            .setView(input)
            .setPositiveButton(android.R.string.ok) { _, _ -> Native.type(input.text.toString()) }
            .setNegativeButton(android.R.string.cancel) { dialog, _ -> dialog.cancel() }
            // The game waits for the text, so it has to go back as well.
            .setOnCancelListener { Native.back() }
            .create()
        input.setOnEditorActionListener { _, _, _ ->
            dialog.getButton(AlertDialog.BUTTON_POSITIVE).performClick()
        }
        dialog.window?.setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_STATE_VISIBLE)
        dialog.show()
        input.requestFocus()
    }

    /** Called by the game, from its own thread, when it cannot run. */
    @Suppress("unused")
    fun showError(text: String) = runOnUiThread {
        if (isFinishing) return@runOnUiThread
        AlertDialog.Builder(this)
            .setTitle(R.string.cannot_run)
            .setMessage(text)
            .setPositiveButton(R.string.close) { _, _ -> finish() }
            .setCancelable(false)
            .show()
    }
}
