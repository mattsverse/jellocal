//! The app bundle carries `GStreamer`'s libraries (scripts/gstreamer.py), which the macOS binary
//! finds through this rpath. A build against Homebrew's `GStreamer` names its libraries by absolute
//! path, so the rpath does no harm there.

fn main() {
    let macos = std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "macos");
    if macos {
        println!(
            "cargo::rustc-link-arg-bins=-Wl,-rpath,@executable_path/../Frameworks/GStreamer.framework/Versions/1.0/lib"
        );
    }
    println!("cargo::rerun-if-changed=build.rs");
}
