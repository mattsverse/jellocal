//! Sets `cfg(gst_player)` where playback goes through `GStreamer`: always on Linux, where Rune's
//! `Player` has no backend, and elsewhere with the `gstreamer` feature.

fn main() {
    println!("cargo::rustc-check-cfg=cfg(gst_player)");
    let linux = std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "linux");
    if linux || std::env::var_os("CARGO_FEATURE_GSTREAMER").is_some() {
        println!("cargo::rustc-cfg=gst_player");
    }
    println!("cargo::rerun-if-changed=build.rs");
}
