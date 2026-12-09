//! Sets `cfg(gst_player)` where playback goes through `GStreamer`: always on Linux, where Rune's
//! `Player` has no backend, and elsewhere with the `gstreamer` feature.

fn main() {
    println!("cargo::rustc-check-cfg=cfg(gst_player)");
    let linux = std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "linux");
    let feature = std::env::var_os("CARGO_FEATURE_GSTREAMER").is_some();
    if linux || feature {
        println!("cargo::rustc-cfg=gst_player");
    }
    // The app bundle carries GStreamer's libraries (scripts/gstreamer.py), which it finds through
    // this rpath. A build against Homebrew's GStreamer names its libraries by absolute path.
    let macos = std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "macos");
    if macos && feature {
        println!(
            "cargo::rustc-link-arg-bins=-Wl,-rpath,@executable_path/../Frameworks/GStreamer.framework/Versions/1.0/lib"
        );
    }
    println!("cargo::rerun-if-changed=build.rs");
}
