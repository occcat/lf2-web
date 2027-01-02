package lf2.shell

/** The library with the game. Its side of this is `crates/lf2-android/src/activity.rs`. */
internal object Native {
    init {
        System.loadLibrary("lf2_android")
    }

    /** What to play. Has to be called before the activity of the game is created. */
    external fun choose(edition: String, game: String, files: String, cache: String)

    /** The player goes back. Returns false if that leaves the game. */
    external fun back(): Boolean

    /** The player has typed what the game asked for. */
    external fun type(text: String)

    external fun padIsThere(pad: Int, isThere: Boolean)

    /** Returns whether the game knows the key. */
    external fun padKey(pad: Int, keyCode: Int, isDown: Boolean): Boolean

    external fun padAxes(
        pad: Int,
        x: Float,
        y: Float,
        hatX: Float,
        hatY: Float,
        leftTrigger: Float,
        rightTrigger: Float,
    )
}
