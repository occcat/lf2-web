package lf2.shell

import android.os.Build
import android.os.Bundle
import android.os.Process
import android.util.Log
import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.WindowManager
import androidx.activity.addCallback
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import com.google.androidgamesdk.GameActivity

private const val TAG = "lf2-pad"

/** Runs `android_main` of `crates/lf2-android`. Does what winit leaves out: full screen and gamepads. */
class MainActivity : GameActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        Log.i("lf2-life", "onCreate saved=${savedInstanceState != null}")
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            window.attributes = window.attributes.apply {
                layoutInDisplayCutoutMode =
                    WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES
            }
        }
        super.onCreate(savedInstanceState)
        fillScreen()
        // Without this, Back destroys the activity while `android_main` runs on.
        onBackPressedDispatcher.addCallback(this) {
            Log.i("lf2-life", "Back")
            moveTaskToBack(true)
        }
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (hasFocus) fillScreen()
    }

    override fun onPause() { Log.i("lf2-life", "onPause"); super.onPause() }
    override fun onResume() { Log.i("lf2-life", "onResume"); super.onResume() }
    override fun onStop() { Log.i("lf2-life", "onStop"); super.onStop() }
    override fun onDestroy() {
        Log.i("lf2-life", "onDestroy finishing=$isFinishing")
        // `GameActivity` waits here for `android_main`, which winit does not end, and an event loop
        // can be made only once per process.
        Process.killProcess(Process.myPid())
    }

    private fun fillScreen() {
        WindowCompat.setDecorFitsSystemWindows(window, false)
        WindowInsetsControllerCompat(window, window.decorView).apply {
            hide(WindowInsetsCompat.Type.systemBars())
            systemBarsBehavior =
                WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        }
    }

    override fun dispatchKeyEvent(event: KeyEvent): Boolean {
        if (event.isFromSource(InputDevice.SOURCE_GAMEPAD) ||
            event.isFromSource(InputDevice.SOURCE_JOYSTICK) ||
            KeyEvent.isGamepadButton(event.keyCode)
        ) {
            Log.i(
                TAG,
                "key ${if (event.action == KeyEvent.ACTION_DOWN) "down" else "up"} " +
                    "${KeyEvent.keyCodeToString(event.keyCode)}(${event.keyCode}) " +
                    "scan=${event.scanCode} repeat=${event.repeatCount} device=${event.deviceId} " +
                    "source=0x${event.source.toString(16)} name=${event.device?.name}",
            )
            return true
        }
        return super.dispatchKeyEvent(event)
    }

    override fun dispatchGenericMotionEvent(event: MotionEvent): Boolean {
        if (event.isFromSource(InputDevice.SOURCE_JOYSTICK)) {
            val axes = intArrayOf(
                MotionEvent.AXIS_X, MotionEvent.AXIS_Y, MotionEvent.AXIS_Z, MotionEvent.AXIS_RZ,
                MotionEvent.AXIS_HAT_X, MotionEvent.AXIS_HAT_Y,
                MotionEvent.AXIS_LTRIGGER, MotionEvent.AXIS_RTRIGGER,
            )
            Log.i(
                TAG,
                "motion action=${event.actionMasked} history=${event.historySize} " +
                    "device=${event.deviceId} source=0x${event.source.toString(16)} " +
                    axes.joinToString(" ") {
                        "${MotionEvent.axisToString(it)}=${event.getAxisValue(it)}"
                    },
            )
            return true
        }
        return super.dispatchGenericMotionEvent(event)
    }
}
