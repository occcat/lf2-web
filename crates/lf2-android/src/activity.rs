//! Between the activity in `android/`, which has the thread of the system, and the game.
//!
//! The functions called `Java_lf2_shell_Native_...` are the methods of `Native.kt`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use jni::errors::{Error, ThrowRuntimeExAndDefault};
use jni::objects::{JObject, JString};
use jni::refs::Global;
use jni::sys::{jboolean, jfloat, jint, jobject};
use jni::{jni_sig, jni_str, Env, EnvUnowned, JValue, JavaVM};
use lf2_desktop::android_pads::{AndroidPads, Axes};
use lf2_desktop::gamepads::PadEvent;
use winit::platform::android::activity::AndroidApp;

/// What the player wants to play, and where its files are.
pub struct Choice {
    pub edition: String,
    pub game: String,
    /// The folder that only this app can read.
    pub files: String,
    pub cache: String,
}

/// What the activity has told since the game last asked.
#[derive(Default)]
pub struct Told {
    /// How often the player has gone back.
    pub backs: u32,
    /// What the player has typed.
    pub text: Option<String>,
}

static CHOICE: Mutex<Option<Choice>> = Mutex::new(None);
static TOLD: Mutex<Told> = Mutex::new(Told {
    backs: 0,
    text: None,
});
static PADS: Mutex<AndroidPads> = Mutex::new(AndroidPads::new());
/// Going back leaves the game. So it is until the title is there, and on the title.
static BACK_LEAVES: AtomicBool = AtomicBool::new(true);

/// Nothing here is half done when a thread ends.
fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn take_choice() -> Option<Choice> {
    lock(&CHOICE).take()
}

pub fn take_told() -> Told {
    std::mem::take(&mut lock(&TOLD))
}

pub fn next_pad_event() -> Option<PadEvent> {
    lock(&PADS).next_event()
}

pub fn set_back_leaves(leaves: bool) {
    BACK_LEAVES.store(leaves, Ordering::Relaxed);
}

/// Opens the keyboard of the system for what the game waits for.
pub fn ask_for_text(app: &AndroidApp) {
    call(app, |env, activity| {
        env.call_method(activity, jni_str!("askForText"), jni_sig!("()V"), &[])?;
        Ok(())
    });
}

/// Tells the player why there is no game. The activity ends after that.
pub fn show_error(app: &AndroidApp, text: &str) {
    call(app, |env, activity| {
        let text = env.new_string(text)?;
        let name = jni_str!("showError");
        let signature = jni_sig!("(Ljava/lang/String;)V");
        env.call_method(activity, name, signature, &[JValue::Object(&text)])?;
        Ok(())
    });
}

fn call(app: &AndroidApp, work: impl FnOnce(&mut Env, &JObject) -> Result<(), Error>) {
    // SAFETY: The pointer belongs to the running virtual machine, as `AndroidApp` promises.
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) };
    let done = vm.attach_current_thread(|env| {
        let activity = app.activity_as_ptr() as jobject;
        // SAFETY: The reference is a global one, and `app` keeps it.
        let activity = unsafe { env.as_cast_raw::<Global<JObject>>(&activity)? };
        work(env, &activity)
    });
    if let Err(err) = done {
        eprintln!("[lf2-android] the activity does not answer: {err}");
    }
}

/// Called before the game starts.
#[no_mangle]
extern "system" fn Java_lf2_shell_Native_choose<'local>(
    mut env: EnvUnowned<'local>,
    _this: JObject<'local>,
    edition: JString<'local>,
    game: JString<'local>,
    files: JString<'local>,
    cache: JString<'local>,
) {
    let done = env.with_env(|_| -> Result<(), Error> {
        *lock(&CHOICE) = Some(Choice {
            edition: edition.to_string(),
            game: game.to_string(),
            files: files.to_string(),
            cache: cache.to_string(),
        });
        Ok(())
    });
    done.resolve::<ThrowRuntimeExAndDefault>()
}

/// The player goes back. Returns whether that is for the game.
#[no_mangle]
extern "system" fn Java_lf2_shell_Native_back(_env: EnvUnowned, _this: JObject) -> jboolean {
    let is_for_game = !BACK_LEAVES.load(Ordering::Relaxed);
    if is_for_game {
        lock(&TOLD).backs += 1;
    }
    is_for_game
}

/// The player has typed what the game asked for.
#[no_mangle]
extern "system" fn Java_lf2_shell_Native_type<'local>(
    mut env: EnvUnowned<'local>,
    _this: JObject<'local>,
    text: JString<'local>,
) {
    let done = env.with_env(|_| -> Result<(), Error> {
        lock(&TOLD).text = Some(text.to_string());
        Ok(())
    });
    done.resolve::<ThrowRuntimeExAndDefault>()
}

#[no_mangle]
extern "system" fn Java_lf2_shell_Native_padIsThere(
    _env: EnvUnowned,
    _this: JObject,
    pad: jint,
    is_there: jboolean,
) {
    let mut pads = lock(&PADS);
    if is_there {
        pads.connected(pad);
    } else {
        pads.disconnected(pad);
    }
}

/// Returns whether the game knows the key.
#[no_mangle]
extern "system" fn Java_lf2_shell_Native_padKey(
    _env: EnvUnowned,
    _this: JObject,
    pad: jint,
    key_code: jint,
    is_down: jboolean,
) -> jboolean {
    lock(&PADS).key(pad, key_code, is_down)
}

#[no_mangle]
#[allow(clippy::too_many_arguments)]
extern "system" fn Java_lf2_shell_Native_padAxes(
    _env: EnvUnowned,
    _this: JObject,
    pad: jint,
    x: jfloat,
    y: jfloat,
    hat_x: jfloat,
    hat_y: jfloat,
    left_trigger: jfloat,
    right_trigger: jfloat,
) {
    let axes = Axes {
        stick: (x, y),
        hat: (hat_x, hat_y),
        triggers: (left_trigger, right_trigger),
    };
    lock(&PADS).axes(pad, &axes);
}
