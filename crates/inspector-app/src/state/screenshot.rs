use gpui::RenderImage;
use image::{Frame, RgbaImage};
use inspector_adb::ScreenshotUpdate;
use inspector_protocol::{DIRTY_FORMAT_PNG, DirtyRectPatch};
use std::sync::Arc;
use zune_core::bytestream::ZCursor;
use zune_core::colorspace::ColorSpace;
use zune_core::options::DecoderOptions;
use zune_jpeg::JpegDecoder;

#[cfg(target_os = "macos")]
use objc2_core_foundation::CFRetained;
#[cfg(target_os = "macos")]
use objc2_core_video::CVPixelBuffer;

/// Zero-copy screenshot storage replacing `gpui::Image::to_image_data` (which performed 3-pass
/// RGB8 → RGBA8 → scalar BGRA copies plus CPU + Metal Sprite Atlas dual residency = 13.28 MB).
///
/// - On macOS: JPEG screenshots decode directly via `zune-jpeg` planar output into a single
///   IOSurface-backed NV12 4:2:0 `CVPixelBuffer` (`~2.49 MB` for 864×1920, **-81% memory**),
///   bound directly to Metal via `window.paint_surface()` with zero GPU copy.
/// - On non-macOS (and PNG/WebP fallback): JPEG decodes in one pass to `ColorSpace::BGRA` directly
///   into `RenderImage` with zero RGB8 intermediate buffer and zero RGBA→BGRA swap.
pub enum ScreenshotSurface {
    #[cfg(target_os = "macos")]
    Nv12 {
        buffer: CFRetained<CVPixelBuffer>,
        width: u32,
        height: u32,
    },
    RenderImage(Arc<RenderImage>),
}

// SAFETY: `CVPixelBuffer` is an immutable, refcounted CoreVideo IOSurface buffer once populated
// before construction; readers only take `CVPixelBufferLockFlags::ReadOnly` locks or hand the
// retained handle to Metal's read-only texture cache.
#[cfg(target_os = "macos")]
unsafe impl Send for ScreenshotSurface {}
#[cfg(target_os = "macos")]
unsafe impl Sync for ScreenshotSurface {}

impl ScreenshotSurface {
    pub fn dimensions(&self) -> (u32, u32) {
        match self {
            #[cfg(target_os = "macos")]
            Self::Nv12 { width, height, .. } => (*width, *height),
            Self::RenderImage(img) => {
                let sz = img.size(0);
                let w: i32 = sz.width.into();
                let h: i32 = sz.height.into();
                (w.max(0) as u32, h.max(0) as u32)
            }
        }
    }

    /// True steady-state CPU+GPU resident memory footprint in bytes.
    /// - `Nv12`: single shared IOSurface backing both CPU reads and Metal `CVMetalTextureCache`
    ///   (`plane0_stride * h + plane1_stride * (h / 2)` ≈ `1.5 B/px`, ~2.49 MB for 864×1920).
    /// - `RenderImage`: CPU BGRA buffer (`4 B/px`) + Metal Sprite Atlas tile copy (`4 B/px`).
    pub fn resident_bytes(&self) -> usize {
        match self {
            #[cfg(target_os = "macos")]
            Self::Nv12 { buffer, .. } => {
                use objc2_core_video::{
                    CVPixelBufferGetBytesPerRowOfPlane, CVPixelBufferGetHeightOfPlane,
                };
                let p0 = CVPixelBufferGetBytesPerRowOfPlane(buffer, 0)
                    * CVPixelBufferGetHeightOfPlane(buffer, 0);
                let p1 = CVPixelBufferGetBytesPerRowOfPlane(buffer, 1)
                    * CVPixelBufferGetHeightOfPlane(buffer, 1);
                p0 + p1
            }
            Self::RenderImage(img) => img.as_bytes(0).map_or(0, |b| b.len() * 2),
        }
    }

    /// Samples `#RRGGBB` at normalized coordinates `(norm_x, norm_y) ∈ [0, 1]` without allocating
    /// any full-frame pixel buffer.
    pub fn sample_pixel_hex(&self, norm_x: f32, norm_y: f32) -> Option<String> {
        match self {
            #[cfg(target_os = "macos")]
            Self::Nv12 {
                buffer,
                width,
                height,
            } => sample_nv12_pixel(buffer, *width, *height, norm_x, norm_y),
            Self::RenderImage(img) => {
                let bytes = img.as_bytes(0)?;
                let sz = img.size(0);
                let w: i32 = sz.width.into();
                let h: i32 = sz.height.into();
                sample_bgra_pixel(bytes, w, h, norm_x, norm_y)
            }
        }
    }

    /// Releases any GPUI Sprite Atlas entry held by a `RenderImage` variant (`Nv12` releases its
    /// IOSurface automatically on `Drop`).
    pub fn drop_from_window(&self, window: &mut gpui::Window, cx: &mut gpui::App) {
        if let Self::RenderImage(img) = self {
            cx.drop_image(img.clone(), Some(window));
        }
    }

    /// Exports current frame pixels as a mutable BGRA byte buffer `(width, height, bgra)` so
    /// lossless dirty-rect patches composite with exact `ΔRGB = 0` color-picking accuracy.
    fn to_bgra_buffer(&self) -> Option<(u32, u32, Vec<u8>)> {
        match self {
            Self::RenderImage(img) => {
                let bytes = img.as_bytes(0)?;
                let sz = img.size(0);
                let w: i32 = sz.width.into();
                let h: i32 = sz.height.into();
                if w <= 0 || h <= 0 {
                    return None;
                }
                Some((w as u32, h as u32, bytes.to_vec()))
            }
            #[cfg(target_os = "macos")]
            Self::Nv12 {
                buffer,
                width,
                height,
            } => nv12_to_bgra_bytes(buffer, *width, *height).map(|b| (*width, *height, b)),
        }
    }
}

/// Outcome of applying a Wire v2 `ScreenshotUpdate` against the current canvas surface.
pub enum ScreenshotApplyResult {
    /// Static frame (`MSG_FRAME_UNCHANGED`): keep existing surface with zero decode/upload/redraw.
    KeepExisting,
    /// Full frame or composited dirty-rect surface ready to swap into `SnapshotStore`.
    Replace(Option<Arc<ScreenshotSurface>>),
}

pub fn apply_screenshot_update(
    existing: Option<&ScreenshotSurface>,
    update: ScreenshotUpdate,
) -> ScreenshotApplyResult {
    match update {
        ScreenshotUpdate::Unchanged => ScreenshotApplyResult::KeepExisting,
        ScreenshotUpdate::Full(bytes) => {
            ScreenshotApplyResult::Replace(decode_screenshot_surface(bytes))
        }
        ScreenshotUpdate::DirtyRect(patch) => {
            ScreenshotApplyResult::Replace(apply_dirty_patch_or_create(existing, &patch))
        }
    }
}

/// Composites a lossless PNG `DirtyRectPatch` onto `existing` (converting NV12 → exact BGRA on
/// first patch so patched pixels suffer zero YCbCr subsampling loss and preserve exact `ΔRGB = 0`
/// for both display rendering and color-picker sampling).
pub fn apply_dirty_patch_or_create(
    existing: Option<&ScreenshotSurface>,
    patch: &DirtyRectPatch,
) -> Option<Arc<ScreenshotSurface>> {
    if patch.format != DIRTY_FORMAT_PNG || patch.data.is_empty() {
        return None;
    }
    let patch_rgba = image::load_from_memory_with_format(&patch.data, image::ImageFormat::Png)
        .ok()?
        .into_rgba8();
    let full_w = patch.full_width as u32;
    let full_h = patch.full_height as u32;
    if full_w == 0 || full_h == 0 {
        return None;
    }

    let mut bgra = match existing.and_then(ScreenshotSurface::to_bgra_buffer) {
        Some((ew, eh, buf)) if ew == full_w && eh == full_h => buf,
        _ => {
            let mut blank = vec![0u8; (full_w as usize) * (full_h as usize) * 4];
            for px in blank.as_chunks_mut::<4>().0 {
                px[3] = 0xFF;
            }
            blank
        }
    };

    let dst_x0 = patch.x as usize;
    let dst_y0 = patch.y as usize;
    let copy_w = (patch.width as usize)
        .min(patch_rgba.width() as usize)
        .min((full_w as usize).saturating_sub(dst_x0));
    let copy_h = (patch.height as usize)
        .min(patch_rgba.height() as usize)
        .min((full_h as usize).saturating_sub(dst_y0));
    let src_raw = patch_rgba.as_raw();
    let src_stride = patch_rgba.width() as usize * 4;
    let dst_stride = full_w as usize * 4;

    for row in 0..copy_h {
        let src_row = &src_raw[row * src_stride..row * src_stride + copy_w * 4];
        let dst_row_off = (dst_y0 + row) * dst_stride + dst_x0 * 4;
        let dst_row = &mut bgra[dst_row_off..dst_row_off + copy_w * 4];
        for col in 0..copy_w {
            let s = col * 4;
            dst_row[s] = src_row[s + 2]; // B
            dst_row[s + 1] = src_row[s + 1]; // G
            dst_row[s + 2] = src_row[s]; // R
            dst_row[s + 3] = src_row[s + 3]; // A
        }
    }

    let img = RgbaImage::from_raw(full_w, full_h, bgra)?;
    Some(Arc::new(ScreenshotSurface::RenderImage(Arc::new(
        RenderImage::new([Frame::new(img)]),
    ))))
}

/// Decodes raw Android screenshot bytes (JPEG / PNG / WebP) into a zero-copy `ScreenshotSurface`
/// and drops the compressed input buffer immediately upon return.
pub fn decode_screenshot_surface(bytes: Vec<u8>) -> Option<Arc<ScreenshotSurface>> {
    if bytes.is_empty() {
        return None;
    }
    if bytes.starts_with(b"\xFF\xD8\xFF") {
        #[cfg(target_os = "macos")]
        if let Some(nv12) = decode_jpeg_to_nv12_surface(&bytes) {
            return Some(Arc::new(nv12));
        }
        return decode_jpeg_to_bgra_render_image(&bytes)
            .map(|img| Arc::new(ScreenshotSurface::RenderImage(img)));
    }
    decode_fallback_to_bgra_render_image(&bytes)
        .map(|img| Arc::new(ScreenshotSurface::RenderImage(img)))
}

/// Single-pass `zune-jpeg` decode straight to `ColorSpace::BGRA` (zero RGB8 copy, zero RGBA→BGRA
/// scalar swap) wrapped directly as a GPUI `RenderImage`.
pub fn decode_jpeg_to_bgra_render_image(bytes: &[u8]) -> Option<Arc<RenderImage>> {
    let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::BGRA);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(bytes), options);
    let bgra = decoder.decode().ok()?;
    let (w, h) = decoder.dimensions()?;
    if w == 0 || h == 0 {
        return None;
    }
    let buf = RgbaImage::from_raw(w as u32, h as u32, bgra)?;
    Some(Arc::new(RenderImage::new([Frame::new(buf)])))
}

/// Decodes PNG / WebP fallback screenshots (`screencap -p` in ReadOnlyFallback mode) to BGRA
/// `RenderImage` without requiring a GPUI `SvgRenderer`.
fn decode_fallback_to_bgra_render_image(bytes: &[u8]) -> Option<Arc<RenderImage>> {
    let format = if bytes.starts_with(b"\x89PNG\r\n\x1A\n") {
        image::ImageFormat::Png
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        image::ImageFormat::WebP
    } else {
        return None;
    };
    let mut rgba = image::load_from_memory_with_format(bytes, format)
        .ok()?
        .into_rgba8();
    for px in rgba.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new([Frame::new(rgba)])))
}

/// Exact JFIF / BT.601 Full-Range YCbCr → RGB conversion matching GPUI's `shaders.metal`
/// (`surface_fragment` lines 959–963) so picked colors match rendered pixels.
pub fn ycbcr_full_range_to_rgb(y: u8, cb: u8, cr: u8) -> (u8, u8, u8) {
    let yf = y as f32;
    let cbf = cb as f32 - 128.0;
    let crf = cr as f32 - 128.0;
    let r = (yf + 1.4020 * crf).round().clamp(0.0, 255.0) as u8;
    let g = (yf - 0.3441 * cbf - 0.7141 * crf).round().clamp(0.0, 255.0) as u8;
    let b = (yf + 1.7720 * cbf).round().clamp(0.0, 255.0) as u8;
    (r, g, b)
}

pub fn sample_bgra_pixel(bytes: &[u8], w: i32, h: i32, norm_x: f32, norm_y: f32) -> Option<String> {
    if w <= 0 || h <= 0 {
        return None;
    }
    let px_x = (norm_x.clamp(0.0, 0.9999) * w as f32) as usize;
    let px_y = (norm_y.clamp(0.0, 0.9999) * h as f32) as usize;
    let off = (px_y * w as usize + px_x) * 4;
    if off + 3 >= bytes.len() {
        return None;
    }
    let b = bytes[off];
    let g = bytes[off + 1];
    let r = bytes[off + 2];
    Some(format!("#{r:02X}{g:02X}{b:02X}"))
}

#[cfg(target_os = "macos")]
fn create_iosurface_nv12_pixel_buffer(
    width: usize,
    height: usize,
) -> Option<CFRetained<CVPixelBuffer>> {
    use objc2_core_foundation::{
        CFDictionary, kCFTypeDictionaryKeyCallBacks, kCFTypeDictionaryValueCallBacks,
    };
    use objc2_core_video::{
        CVPixelBufferCreate, kCVPixelBufferIOSurfacePropertiesKey,
        kCVPixelFormatType_420YpCbCr8BiPlanarFullRange, kCVReturnSuccess,
    };
    use std::ffi::c_void;
    use std::ptr::{self, NonNull};

    // Pass `{ kCVPixelBufferIOSurfacePropertiesKey: {} }` so Metal's `CVMetalTextureCache`
    // can zero-copy bind Plane 0 (Y) and Plane 1 (CbCr) directly from the backing IOSurface.
    let empty_dict = unsafe {
        CFDictionary::new(
            None,
            ptr::null_mut(),
            ptr::null_mut(),
            0,
            &kCFTypeDictionaryKeyCallBacks,
            &kCFTypeDictionaryValueCallBacks,
        )?
    };
    let mut key: *const c_void =
        (unsafe { kCVPixelBufferIOSurfacePropertiesKey } as *const _ as *const c_void);
    let mut val: *const c_void = (CFRetained::as_ptr(&empty_dict).as_ptr()).cast();
    let attrs = unsafe {
        CFDictionary::new(
            None,
            &mut key,
            &mut val,
            1,
            &kCFTypeDictionaryKeyCallBacks,
            &kCFTypeDictionaryValueCallBacks,
        )?
    };

    let mut out_ptr: *mut CVPixelBuffer = ptr::null_mut();
    let status = unsafe {
        CVPixelBufferCreate(
            None,
            width,
            height,
            kCVPixelFormatType_420YpCbCr8BiPlanarFullRange,
            Some(&attrs),
            NonNull::from(&mut out_ptr),
        )
    };
    if status != kCVReturnSuccess {
        return None;
    }
    NonNull::new(out_ptr).map(|nn| unsafe { CFRetained::from_raw(nn) })
}

/// Decodes a 3-component YCbCr JPEG directly into an IOSurface-backed NV12 `CVPixelBuffer`:
/// - For 4:2:0 JPEGs (Android `Bitmap.compress(JPEG)` default): writes Y directly into Plane 0
///   with zero copy, and zips Cb/Cr directly into Plane 1.
/// - For 4:4:4 or 4:2:2 JPEGs: writes Y directly into Plane 0 and box-downsamples Cb/Cr into Plane 1.
/// - Returns `None` for non-YCbCr / odd-sized / grayscale JPEGs so caller falls back to BGRA.
#[cfg(target_os = "macos")]
fn decode_jpeg_to_nv12_surface(bytes: &[u8]) -> Option<ScreenshotSurface> {
    use objc2_core_video::{
        CVPixelBufferGetBaseAddressOfPlane, CVPixelBufferGetBytesPerRowOfPlane,
        CVPixelBufferGetHeightOfPlane, CVPixelBufferGetWidthOfPlane, CVPixelBufferLockBaseAddress,
        CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress, kCVReturnSuccess,
    };

    let mut decoder = JpegDecoder::new(ZCursor::new(bytes));
    decoder.decode_headers().ok()?;
    if decoder.input_colorspace() != Some(ColorSpace::YCbCr) {
        return None;
    }
    let (w, h) = decoder.dimensions()?;
    if w < 2 || h < 2 || w % 2 != 0 || h % 2 != 0 {
        return None;
    }

    let mut raw = decoder.raw_output();
    if raw.num_components()? != 3 {
        return None;
    }
    let layout = raw.layout()?;
    let y_info = layout[0];
    let cb_info = layout[1];
    let cr_info = layout[2];
    if y_info.width != w
        || y_info.height != h
        || cb_info.width != cr_info.width
        || cb_info.height != cr_info.height
    {
        return None;
    }
    let target_cw = w / 2;
    let target_ch = h / 2;
    let valid_chroma = (cb_info.width == target_cw || cb_info.width == w)
        && (cb_info.height == target_ch || cb_info.height == h);
    if !valid_chroma {
        return None;
    }

    let pixel_buffer = create_iosurface_nv12_pixel_buffer(w, h)?;
    let lock_status =
        unsafe { CVPixelBufferLockBaseAddress(&pixel_buffer, CVPixelBufferLockFlags::empty()) };
    if lock_status != kCVReturnSuccess {
        return None;
    }

    let decode_res = (|| -> Option<()> {
        let p0_w = CVPixelBufferGetWidthOfPlane(&pixel_buffer, 0);
        let p0_h = CVPixelBufferGetHeightOfPlane(&pixel_buffer, 0);
        let p0_stride = CVPixelBufferGetBytesPerRowOfPlane(&pixel_buffer, 0);
        let p0_ptr = CVPixelBufferGetBaseAddressOfPlane(&pixel_buffer, 0).cast::<u8>();
        let p1_w = CVPixelBufferGetWidthOfPlane(&pixel_buffer, 1);
        let p1_h = CVPixelBufferGetHeightOfPlane(&pixel_buffer, 1);
        let p1_stride = CVPixelBufferGetBytesPerRowOfPlane(&pixel_buffer, 1);
        let p1_ptr = CVPixelBufferGetBaseAddressOfPlane(&pixel_buffer, 1).cast::<u8>();
        if p0_ptr.is_null()
            || p1_ptr.is_null()
            || p0_w < w
            || p0_h < h
            || p0_stride < w
            || p1_w < target_cw
            || p1_h < target_ch
            || p1_stride < target_cw * 2
        {
            return None;
        }

        // SAFETY: `pixel_buffer` is exclusively locked for CPU writing; plane 0 holds at least
        // `p0_stride * p0_h` valid bytes, and plane 1 holds at least `p1_stride * p1_h` bytes.
        let y_plane = unsafe { std::slice::from_raw_parts_mut(p0_ptr, p0_stride * p0_h) };
        let uv_plane = unsafe { std::slice::from_raw_parts_mut(p1_ptr, p1_stride * p1_h) };

        let cb_stride = cb_info.width;
        let cr_stride = cr_info.width;
        let mut cb_buf = vec![0u8; cb_stride * cb_info.height];
        let mut cr_buf = vec![0u8; cr_stride * cr_info.height];
        {
            let mut planes: [&mut [u8]; 3] = [y_plane, &mut cb_buf, &mut cr_buf];
            let strides = [p0_stride, cb_stride, cr_stride];
            raw.decode_into_planes_strided(&mut planes, &strides).ok()?;
        }

        // Interleave Cb/Cr into Plane 1 (`NV12`: [Cb0, Cr0, Cb1, Cr1, ...]).
        let x_step = cb_info.width / target_cw;
        let y_step = cb_info.height / target_ch;
        for row in 0..target_ch {
            let dst_row = &mut uv_plane[row * p1_stride..row * p1_stride + target_cw * 2];
            if x_step == 1 && y_step == 1 {
                let src_off = row * cb_stride;
                let cb_row = &cb_buf[src_off..src_off + target_cw];
                let cr_row = &cr_buf[src_off..src_off + target_cw];
                for col in 0..target_cw {
                    dst_row[col * 2] = cb_row[col];
                    dst_row[col * 2 + 1] = cr_row[col];
                }
            } else {
                let sy0 = row * y_step;
                let sy1 = (sy0 + y_step - 1).min(cb_info.height - 1);
                for col in 0..target_cw {
                    let sx0 = col * x_step;
                    let sx1 = (sx0 + x_step - 1).min(cb_info.width - 1);
                    let cb_avg = (cb_buf[sy0 * cb_stride + sx0] as u16
                        + cb_buf[sy0 * cb_stride + sx1] as u16
                        + cb_buf[sy1 * cb_stride + sx0] as u16
                        + cb_buf[sy1 * cb_stride + sx1] as u16
                        + 2)
                        >> 2;
                    let cr_avg = (cr_buf[sy0 * cr_stride + sx0] as u16
                        + cr_buf[sy0 * cr_stride + sx1] as u16
                        + cr_buf[sy1 * cr_stride + sx0] as u16
                        + cr_buf[sy1 * cr_stride + sx1] as u16
                        + 2)
                        >> 2;
                    dst_row[col * 2] = cb_avg as u8;
                    dst_row[col * 2 + 1] = cr_avg as u8;
                }
            }
        }
        Some(())
    })();

    let _ =
        unsafe { CVPixelBufferUnlockBaseAddress(&pixel_buffer, CVPixelBufferLockFlags::empty()) };
    decode_res?;

    Some(ScreenshotSurface::Nv12 {
        buffer: pixel_buffer,
        width: w as u32,
        height: h as u32,
    })
}

#[cfg(target_os = "macos")]
fn sample_nv12_pixel(
    buffer: &CVPixelBuffer,
    width: u32,
    height: u32,
    norm_x: f32,
    norm_y: f32,
) -> Option<String> {
    use objc2_core_video::{
        CVPixelBufferGetBaseAddressOfPlane, CVPixelBufferGetBytesPerRowOfPlane,
        CVPixelBufferGetHeightOfPlane, CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags,
        CVPixelBufferUnlockBaseAddress, kCVReturnSuccess,
    };

    if width == 0 || height == 0 {
        return None;
    }
    let px_x = (norm_x.clamp(0.0, 0.9999) * width as f32) as usize;
    let px_y = (norm_y.clamp(0.0, 0.9999) * height as f32) as usize;

    let status = unsafe { CVPixelBufferLockBaseAddress(buffer, CVPixelBufferLockFlags::ReadOnly) };
    if status != kCVReturnSuccess {
        return None;
    }

    let sampled = (|| -> Option<String> {
        let p0_ptr = CVPixelBufferGetBaseAddressOfPlane(buffer, 0).cast::<u8>();
        let p0_stride = CVPixelBufferGetBytesPerRowOfPlane(buffer, 0);
        let p0_h = CVPixelBufferGetHeightOfPlane(buffer, 0);
        let p1_ptr = CVPixelBufferGetBaseAddressOfPlane(buffer, 1).cast::<u8>();
        let p1_stride = CVPixelBufferGetBytesPerRowOfPlane(buffer, 1);
        let p1_h = CVPixelBufferGetHeightOfPlane(buffer, 1);
        if p0_ptr.is_null() || p1_ptr.is_null() || px_y >= p0_h || (px_y / 2) >= p1_h {
            return None;
        }
        let y_off = px_y * p0_stride + px_x;
        let uv_off = (px_y / 2) * p1_stride + (px_x / 2) * 2;
        if y_off >= p0_stride * p0_h || uv_off + 1 >= p1_stride * p1_h {
            return None;
        }
        // SAFETY: `buffer` is locked read-only and offsets are bounds-checked against plane sizes.
        let (y, cb, cr) = unsafe {
            (
                *p0_ptr.add(y_off),
                *p1_ptr.add(uv_off),
                *p1_ptr.add(uv_off + 1),
            )
        };
        let (r, g, b) = ycbcr_full_range_to_rgb(y, cb, cr);
        Some(format!("#{r:02X}{g:02X}{b:02X}"))
    })();

    let _ = unsafe { CVPixelBufferUnlockBaseAddress(buffer, CVPixelBufferLockFlags::ReadOnly) };
    sampled
}

#[cfg(target_os = "macos")]
fn nv12_to_bgra_bytes(buffer: &CVPixelBuffer, width: u32, height: u32) -> Option<Vec<u8>> {
    use objc2_core_video::{
        CVPixelBufferGetBaseAddressOfPlane, CVPixelBufferGetBytesPerRowOfPlane,
        CVPixelBufferGetHeightOfPlane, CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags,
        CVPixelBufferUnlockBaseAddress, kCVReturnSuccess,
    };

    let w = width as usize;
    let h = height as usize;
    if w == 0 || h == 0 {
        return None;
    }
    let status = unsafe { CVPixelBufferLockBaseAddress(buffer, CVPixelBufferLockFlags::ReadOnly) };
    if status != kCVReturnSuccess {
        return None;
    }

    let out = (|| -> Option<Vec<u8>> {
        let p0_ptr = CVPixelBufferGetBaseAddressOfPlane(buffer, 0).cast::<u8>();
        let p0_stride = CVPixelBufferGetBytesPerRowOfPlane(buffer, 0);
        let p0_h = CVPixelBufferGetHeightOfPlane(buffer, 0);
        let p1_ptr = CVPixelBufferGetBaseAddressOfPlane(buffer, 1).cast::<u8>();
        let p1_stride = CVPixelBufferGetBytesPerRowOfPlane(buffer, 1);
        let p1_h = CVPixelBufferGetHeightOfPlane(buffer, 1);
        if p0_ptr.is_null() || p1_ptr.is_null() || p0_h < h || p1_h < (h / 2) {
            return None;
        }
        // SAFETY: `buffer` is locked ReadOnly and plane bounds were validated above.
        let y_plane = unsafe { std::slice::from_raw_parts(p0_ptr, p0_stride * p0_h) };
        let uv_plane = unsafe { std::slice::from_raw_parts(p1_ptr, p1_stride * p1_h) };

        let mut bgra = vec![0u8; w * h * 4];
        for row in 0..h {
            let y_row = &y_plane[row * p0_stride..row * p0_stride + w];
            let uv_row = &uv_plane[(row / 2) * p1_stride..(row / 2) * p1_stride + (w / 2) * 2];
            let dst_row = &mut bgra[row * w * 4..(row + 1) * w * 4];
            for (col, &yv) in y_row.iter().enumerate() {
                let uv_off = (col / 2).min((w / 2).saturating_sub(1)) * 2;
                let cb = uv_row[uv_off];
                let cr = uv_row[uv_off + 1];
                let (r, g, b) = ycbcr_full_range_to_rgb(yv, cb, cr);
                let d = col * 4;
                dst_row[d] = b;
                dst_row[d + 1] = g;
                dst_row[d + 2] = r;
                dst_row[d + 3] = 0xFF;
            }
        }
        Some(bgra)
    })();

    let _ = unsafe { CVPixelBufferUnlockBaseAddress(buffer, CVPixelBufferLockFlags::ReadOnly) };
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageEncoder as _, Rgb, RgbImage};
    use std::time::Instant;

    fn make_quadrant_rgb(w: u32, h: u32) -> RgbImage {
        let mut img = RgbImage::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let px = match (x < w / 2, y < h / 2) {
                    (true, true) => Rgb([255, 0, 0]),      // top-left: red
                    (false, true) => Rgb([0, 255, 0]),     // top-right: green
                    (true, false) => Rgb([0, 0, 255]),     // bottom-left: blue
                    (false, false) => Rgb([51, 102, 153]), // bottom-right: #336699
                };
                img.put_pixel(x, y, px);
            }
        }
        img
    }

    fn encode_jpeg(img: &RgbImage, quality: u8) -> Vec<u8> {
        let mut out = Vec::new();
        let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality);
        enc.encode_image(img).expect("encode jpeg");
        out
    }

    fn parse_hex_rgb(hex: &str) -> (i32, i32, i32) {
        let s = hex.strip_prefix('#').expect("hex prefix");
        let r = i32::from_str_radix(&s[0..2], 16).unwrap();
        let g = i32::from_str_radix(&s[2..4], 16).unwrap();
        let b = i32::from_str_radix(&s[4..6], 16).unwrap();
        (r, g, b)
    }

    fn assert_rgb_close(actual_hex: &str, expected: (i32, i32, i32), max_delta: i32) {
        let got = parse_hex_rgb(actual_hex);
        assert!(
            (got.0 - expected.0).abs() <= max_delta
                && (got.1 - expected.1).abs() <= max_delta
                && (got.2 - expected.2).abs() <= max_delta,
            "pixel {actual_hex} ({got:?}) diverged from expected {expected:?} by > {max_delta}"
        );
    }

    #[test]
    fn zero_copy_jpeg_decode_cuts_resident_memory_over_50_percent_and_preserves_color_picking() {
        let w = 864u32;
        let h = 1920u32;
        let rgb = make_quadrant_rgb(w, h);
        let jpeg = encode_jpeg(&rgb, 88);

        // Old baseline: BGRA RenderImage (4 B/px CPU) + Metal Sprite Atlas (4 B/px GPU) = 13.27 MB
        let legacy_resident_bytes = (w as usize) * (h as usize) * 4 * 2;
        assert_eq!(legacy_resident_bytes, 13_271_040);

        // 1. Single-pass zune-jpeg BGRA RenderImage path (non-macOS / fallback)
        let t_bgra0 = Instant::now();
        let bgra_img = decode_jpeg_to_bgra_render_image(&jpeg).expect("zune-jpeg BGRA decode");
        let bgra_us = t_bgra0.elapsed().as_micros();
        let bgra_surface = ScreenshotSurface::RenderImage(bgra_img);
        assert_eq!(bgra_surface.dimensions(), (w, h));
        assert_rgb_close(
            &bgra_surface.sample_pixel_hex(0.25, 0.25).unwrap(),
            (255, 0, 0),
            6,
        );
        assert_rgb_close(
            &bgra_surface.sample_pixel_hex(0.75, 0.25).unwrap(),
            (0, 255, 0),
            6,
        );
        assert_rgb_close(
            &bgra_surface.sample_pixel_hex(0.25, 0.75).unwrap(),
            (0, 0, 255),
            6,
        );
        assert_rgb_close(
            &bgra_surface.sample_pixel_hex(0.75, 0.75).unwrap(),
            (51, 102, 153),
            6,
        );

        // 2. Platform primary path (macOS: IOSurface NV12 CVPixelBuffer; other: zune-jpeg BGRA)
        let t_surf0 = Instant::now();
        let surface = decode_screenshot_surface(jpeg).expect("decode surface");
        let surf_us = t_surf0.elapsed().as_micros();
        assert_eq!(surface.dimensions(), (w, h));
        assert_rgb_close(
            &surface.sample_pixel_hex(0.25, 0.25).unwrap(),
            (255, 0, 0),
            6,
        );
        assert_rgb_close(
            &surface.sample_pixel_hex(0.75, 0.25).unwrap(),
            (0, 255, 0),
            6,
        );
        assert_rgb_close(
            &surface.sample_pixel_hex(0.25, 0.75).unwrap(),
            (0, 0, 255),
            6,
        );
        assert_rgb_close(
            &surface.sample_pixel_hex(0.75, 0.75).unwrap(),
            (51, 102, 153),
            6,
        );

        let resident = surface.resident_bytes();
        let reduction_pct = (1.0 - (resident as f64 / legacy_resident_bytes as f64)) * 100.0;
        eprintln!(
            "[WP-09 Image Pipeline] 864x1920 JPEG: bgra_decode={}us surface_decode={}us legacy_resident={:.2}MB new_resident={:.2}MB reduction={:.1}%",
            bgra_us,
            surf_us,
            legacy_resident_bytes as f64 / (1024.0 * 1024.0),
            resident as f64 / (1024.0 * 1024.0),
            reduction_pct
        );

        #[cfg(target_os = "macos")]
        {
            assert!(
                matches!(*surface, ScreenshotSurface::Nv12 { .. }),
                "macOS 4:2:0 JPEG must decode to zero-copy NV12 CVPixelBuffer"
            );
            assert!(
                reduction_pct >= 50.0,
                "expected >= 50% screenshot memory reduction vs 13.28MB baseline, got {reduction_pct:.1}%"
            );
            assert!(
                resident < 3 * 1024 * 1024,
                "expected NV12 CVPixelBuffer < 3 MiB, got {resident} bytes"
            );
        }
    }

    #[test]
    fn png_fallback_decodes_exact_pixels_and_rejects_empty_or_corrupt_bytes() {
        let mut png_bytes = Vec::new();
        let mut img = image::RgbaImage::new(2, 2);
        img.put_pixel(0, 0, image::Rgba([0xFF, 0x00, 0x00, 0xFF]));
        img.put_pixel(1, 0, image::Rgba([0x00, 0xFF, 0x00, 0xFF]));
        img.put_pixel(0, 1, image::Rgba([0x00, 0x00, 0xFF, 0xFF]));
        img.put_pixel(1, 1, image::Rgba([0x12, 0x34, 0x56, 0xFF]));
        image::codecs::png::PngEncoder::new(&mut png_bytes)
            .write_image(&img, 2, 2, image::ExtendedColorType::Rgba8)
            .unwrap();

        let surf = decode_screenshot_surface(png_bytes).expect("decode png");
        assert_eq!(surf.dimensions(), (2, 2));
        assert_eq!(surf.sample_pixel_hex(0.0, 0.0).as_deref(), Some("#FF0000"));
        assert_eq!(surf.sample_pixel_hex(0.9, 0.1).as_deref(), Some("#00FF00"));
        assert_eq!(surf.sample_pixel_hex(0.1, 0.9).as_deref(), Some("#0000FF"));
        assert_eq!(surf.sample_pixel_hex(0.9, 0.9).as_deref(), Some("#123456"));

        assert!(decode_screenshot_surface(Vec::new()).is_none());
        assert!(decode_screenshot_surface(b"not an image".to_vec()).is_none());
        assert!(decode_screenshot_surface(b"\xFF\xD8\xFF\xE0corrupt".to_vec()).is_none());
    }

    #[test]
    fn sample_bgra_pixel_converts_bgra_clamps_bounds_and_rejects_short_buffers() {
        let buf: Vec<u8> = vec![
            0x00, 0x00, 0xFF, 0xFF, // (0,0) #FF0000
            0x00, 0xFF, 0x00, 0xFF, // (1,0) #00FF00
            0xFF, 0x00, 0x00, 0xFF, // (0,1) #0000FF
            0x56, 0x34, 0x12, 0xFF, // (1,1) #123456
        ];
        assert_eq!(
            sample_bgra_pixel(&buf, 2, 2, 0.0, 0.0).as_deref(),
            Some("#FF0000")
        );
        assert_eq!(
            sample_bgra_pixel(&buf, 2, 2, 0.9, 0.1).as_deref(),
            Some("#00FF00")
        );
        assert_eq!(
            sample_bgra_pixel(&buf, 2, 2, 0.1, 0.9).as_deref(),
            Some("#0000FF")
        );
        assert_eq!(
            sample_bgra_pixel(&buf, 2, 2, 1.5, 1.5).as_deref(),
            Some("#123456")
        );
        assert_eq!(
            sample_bgra_pixel(&buf, 2, 2, -0.5, -0.5).as_deref(),
            Some("#FF0000")
        );
        assert_eq!(sample_bgra_pixel(&buf, 0, 2, 0.5, 0.5), None);
        assert_eq!(sample_bgra_pixel(&buf[..4], 2, 2, 0.9, 0.9), None);
    }

    #[test]
    fn dirty_rect_lossless_patch_composites_over_nv12_and_bgra_with_exact_zero_delta_rgb() {
        let w = 200u32;
        let h = 200u32;
        let base_rgb = make_quadrant_rgb(w, h);
        let base_jpeg = encode_jpeg(&base_rgb, 90);
        let base_surface = decode_screenshot_surface(base_jpeg).expect("decode base");

        // Create a lossless #00FF00 PNG dirty patch at (20, 30, 60x40) — inside top-left red quadrant!
        let mut patch_png = Vec::new();
        let patch_img = image::RgbaImage::from_pixel(60, 40, image::Rgba([0x00, 0xFF, 0x00, 0xFF]));
        image::codecs::png::PngEncoder::new(&mut patch_png)
            .write_image(&patch_img, 60, 40, image::ExtendedColorType::Rgba8)
            .unwrap();

        let patch = DirtyRectPatch {
            format: DIRTY_FORMAT_PNG,
            full_width: w as u16,
            full_height: h as u16,
            x: 20,
            y: 30,
            width: 60,
            height: 40,
            data: patch_png,
        };

        let patched = apply_dirty_patch_or_create(Some(base_surface.as_ref()), &patch)
            .expect("composite dirty patch");
        assert_eq!(patched.dimensions(), (w, h));

        // Center of dirty rect (50, 50) -> norm (0.25, 0.25): MUST be exact #00FF00 (ΔRGB = 0)!
        assert_eq!(
            patched
                .sample_pixel_hex(50.0 / w as f32, 50.0 / h as f32)
                .as_deref(),
            Some("#00FF00"),
            "patched dirty-rect center must preserve exact ΔRGB = 0 for color picker"
        );
        // Outside dirty rect in top-left quadrant (5, 5): stays red!
        assert_rgb_close(
            &patched
                .sample_pixel_hex(5.0 / w as f32, 5.0 / h as f32)
                .unwrap(),
            (255, 0, 0),
            6,
        );
        // FrameUnchanged returns KeepExisting with zero decode
        assert!(matches!(
            apply_screenshot_update(Some(patched.as_ref()), ScreenshotUpdate::Unchanged),
            ScreenshotApplyResult::KeepExisting
        ));
    }
}
