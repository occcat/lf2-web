//! Reads the text that the player copied elsewhere, to paste it into an input box of the game.

/// More than fits into any input box, and little enough to look through at once.
const MAX_CHARS: usize = 512;

/// The text on the clipboard of the system, or `None` if it holds none or cannot be read.
pub fn read_text() -> Option<String> {
    let text = system_text()?;
    Some(text.chars().take(MAX_CHARS).collect())
}

#[cfg(not(target_os = "android"))]
fn system_text() -> Option<String> {
    arboard::Clipboard::new().ok()?.get_text().ok()
}

/// The activity around the game has the clipboard.
#[cfg(target_os = "android")]
fn system_text() -> Option<String> {
    None
}
