//! Hardware-decoded frames handed to Rune without a copy, where `GStreamer` says where they are.
//!
//! The one module allowed `unsafe` (see Cargo.toml's lints): `GStreamer`'s Rust bindings have no
//! safe way to reach the platform buffer behind a decoded frame, so it's read from the C struct.
//! Everything past that is Rune's safe API.
//!
//! macOS: `vtdec` decodes with `VideoToolbox` into IOSurface-backed `CVPixelBuffer`s and attaches
//! each to its `GStreamer` buffer as a `GstCoreVideoMeta`; Rune samples the surface in place.
//! Frames from a software decoder have no such meta and are copied as before.

#![allow(
    unsafe_code,
    reason = "GStreamer's bindings have no safe way to the platform buffer behind a decoded frame"
)]

use gstreamer as gst;
use gstreamer::glib;
use objc2_core_foundation::{CFGetTypeID, CFRetained};
use objc2_core_video::{CVPixelBuffer, CVPixelBufferGetTypeID};
use std::ffi::c_void;
use std::ptr::NonNull;

/// `GstCoreVideoMeta`, from gst-plugins-bad's `sys/applemedia/corevideobuffer.h` (the same
/// since `GStreamer` 1.6): the `GstMeta` header, then the retained `CVBufferRef`, then the same
/// pointer as a `CVPixelBufferRef`.
#[repr(C)]
struct CoreVideoMeta {
    _meta: gst::ffi::GstMeta,
    cvbuf: *mut c_void,
    _pixbuf: *mut c_void,
}

/// The name `vtdec` registers its meta's API under (`gst_core_video_meta_api_get_type`). The
/// type exists only once the `applemedia` plugin has loaded, so it's looked up each time.
const CORE_VIDEO_META_API: &str = "GstCoreVideoMetaAPI";

/// The `CVPixelBuffer` `VideoToolbox` decoded `buffer` into, retained, if it was decoded so.
pub fn pixel_buffer(buffer: &gst::BufferRef) -> Option<CFRetained<CVPixelBuffer>> {
    let api = glib::Type::from_name(CORE_VIDEO_META_API)?;
    let meta = buffer.iter_meta::<gst::Meta>().find(|m| m.api() == api)?;
    // SAFETY: a meta of the `GstCoreVideoMetaAPI` API is a `GstCoreVideoMeta`, laid out as
    // `CoreVideoMeta`; `applemedia` registers no other meta under that API. It's attached to
    // `buffer`, which this borrow keeps alive, so the read is of a live struct.
    let cvbuf = unsafe { (*meta.as_ptr().cast::<CoreVideoMeta>()).cvbuf };
    let cvbuf = NonNull::new(cvbuf.cast::<CVPixelBuffer>())?;
    // SAFETY: the meta holds a retain on `cvbuf` (`CVBufferRetain` in `gst_core_video_meta_add`)
    // for as long as `buffer` lives, so it's a live CoreVideo buffer; retaining it here keeps it
    // alive past `buffer`. Its pixels don't change after this: `VideoToolbox` hands each decoded
    // frame out once and reuses a pixel buffer from its pool only after every retain on it has
    // been released, this one included.
    let retained = unsafe { CFRetained::retain(cvbuf) };
    // `cvbuf` is any CVBuffer; only a pixel buffer has planes to sample.
    (CFGetTypeID(Some(&retained)) == CVPixelBufferGetTypeID()).then_some(retained)
}
