//! Runs the benchmarks natively, or exports them to the Node runner on wasm32.

#[cfg(not(target_arch = "wasm32"))]
#[path = "native.rs"]
mod host;
#[cfg(target_arch = "wasm32")]
#[path = "wasm.rs"]
mod host;

fn main() {
    #[cfg(not(target_arch = "wasm32"))]
    host::run();
}
