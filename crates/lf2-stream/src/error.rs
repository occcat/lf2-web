//! Error types for content-addressed pack verification, decoding, and streaming.

use core::fmt;

/// Unified error type returned by `lf2-stream` verification, decoding, and HTTP/CAS pipelines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StreamError {
    /// Path violated strict lowercase POSIX relative path rules (`..`, `/abs`, `C:\`, `\0`, empty).
    InvalidPath(String),
    /// Blob SHA-256 digest failed pre-decompression integrity check.
    Sha256Mismatch { expected: String, actual: String },
    /// `pack.json` `manifest_root_sha256` did not match the computed canonical manifest digest.
    ManifestRootMismatch { expected: String, actual: String },
    /// Unsupported `schema_version` in `pack.json`.
    UnsupportedSchemaVersion(u32),
    /// Anti-zip-bomb guard halted decompression at `cap + 1` bytes.
    DecompressCapExceeded { cap: usize, read_bytes: usize },
    /// The content of a file is packed once more, which the engine would unpack without a limit.
    NestedCompression(String),
    /// A picture that is too big, cut off, or in a format that packing does not write.
    UnusablePicture(String),
    /// Untrusted remote Lua script failed capability-less `lf2-lua` sandbox validation.
    LuaSandboxViolation(String),
    /// Codec or container decoding error (Zstd, Zlib, WAV, UTF-8).
    Codec(String),
    /// Manifest JSON parse/serialize error.
    Json(String),
    /// Local CAS filesystem I/O error.
    Io(String),
    /// HTTP/HTTPS network transport error.
    Http(String),
}

impl fmt::Display for StreamError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidPath(msg) => write!(f, "invalid VFS path: {msg}"),
            Self::Sha256Mismatch { expected, actual } => {
                write!(f, "SHA-256 mismatch: expected {expected}, got {actual}")
            }
            Self::ManifestRootMismatch { expected, actual } => {
                write!(
                    f,
                    "manifest_root_sha256 mismatch: expected {expected}, got {actual}"
                )
            }
            Self::UnsupportedSchemaVersion(v) => {
                write!(f, "unsupported pack manifest schema_version {v}")
            }
            Self::DecompressCapExceeded { cap, read_bytes } => {
                write!(
                    f,
                    "decompression byte cap exceeded (cap={cap}, halted at {read_bytes} bytes)"
                )
            }
            Self::NestedCompression(path) => write!(f, "{path} is packed twice"),
            Self::UnusablePicture(path) => write!(f, "{path} is not a usable picture"),
            Self::LuaSandboxViolation(msg) => write!(f, "untrusted Lua rejected: {msg}"),
            Self::Codec(msg) => write!(f, "codec error: {msg}"),
            Self::Json(msg) => write!(f, "manifest JSON error: {msg}"),
            Self::Io(msg) => write!(f, "CAS I/O error: {msg}"),
            Self::Http(msg) => write!(f, "HTTP fetch error: {msg}"),
        }
    }
}

impl std::error::Error for StreamError {}
