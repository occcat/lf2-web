package lf2.shell

import android.content.Context
import android.hardware.input.InputManager
import android.view.InputDevice
import android.view.InputEvent
import android.view.KeyEvent
import android.view.MotionEvent

/**
 * Tells the game about gamepads, in the numbers of Android. What they mean is up to
 * `crates/lf2-desktop/src/android_pads.rs`.
 */
internal class Pads(context: Context) : InputManager.InputDeviceListener {
    private val system = context.getSystemService(InputManager::class.java)
    private val known = mutableSetOf<Int>()

    fun start() {
        system.registerInputDeviceListener(this, null)
        system.inputDeviceIds.forEach(::onInputDeviceAdded)
    }

    override fun onInputDeviceAdded(id: Int) {
        val device = InputDevice.getDevice(id) ?: return
        // Some phones have devices that only say they were gamepads, for keys on their sides.
        if (isGamepad(device) && device.hasKeys(KeyEvent.KEYCODE_BUTTON_A)[0]) add(id)
    }

    override fun onInputDeviceRemoved(id: Int) {
        if (known.remove(id)) Native.padIsThere(id, false)
    }

    override fun onInputDeviceChanged(id: Int) {}

    private fun isGamepad(device: InputDevice) =
        !device.isVirtual && device.supportsSource(InputDevice.SOURCE_GAMEPAD)

    private fun add(id: Int) {
        if (known.add(id)) Native.padIsThere(id, true)
    }

    /** Whether an event is from a gamepad. One that was not recognized is, once it does something. */
    private fun isFromPad(event: InputEvent, looksLikeIt: Boolean): Boolean {
        if (event.deviceId in known) return true
        val device = event.device ?: return false
        if (!looksLikeIt || device.isVirtual) return false
        add(event.deviceId)
        return true
    }

    /** Returns whether the event was for the game. */
    fun take(event: KeyEvent): Boolean {
        if (!isFromPad(event, KeyEvent.isGamepadButton(event.keyCode))) return false
        return when (event.action) {
            KeyEvent.ACTION_DOWN -> Native.padKey(event.deviceId, event.keyCode, true)
            KeyEvent.ACTION_UP -> Native.padKey(event.deviceId, event.keyCode, false)
            else -> false
        }
    }

    fun take(event: MotionEvent): Boolean {
        val isStick = event.isFromSource(InputDevice.SOURCE_JOYSTICK)
        if (!isStick || !isFromPad(event, true)) return false
        // Only where it is now counts, not the way there.
        Native.padAxes(
            event.deviceId,
            event.getAxisValue(MotionEvent.AXIS_X),
            event.getAxisValue(MotionEvent.AXIS_Y),
            event.getAxisValue(MotionEvent.AXIS_HAT_X),
            event.getAxisValue(MotionEvent.AXIS_HAT_Y),
            maxOf(
                event.getAxisValue(MotionEvent.AXIS_LTRIGGER),
                event.getAxisValue(MotionEvent.AXIS_BRAKE),
            ),
            maxOf(
                event.getAxisValue(MotionEvent.AXIS_RTRIGGER),
                event.getAxisValue(MotionEvent.AXIS_GAS),
            ),
        )
        return true
    }
}
