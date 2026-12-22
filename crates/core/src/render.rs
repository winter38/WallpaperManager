//! Rendering a picture for a monitor through WIC (section 9.1). JPEG is decoded straight at a reduced
//! scale (1/2, 1/4, 1/8), orientation comes from EXIF, the result is a JPEG of the exact size.
//! The calling thread must initialize COM first.

use std::path::Path;

use windows::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE};
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::StructuredStorage::{IPropertyBag2, PROPBAG2, PROPVARIANT};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IEnumUnknown};
use windows::Win32::System::Variant::VARIANT;
use windows::core::{GUID, Interface, PCWSTR, PWSTR};

use crate::index::format;
use crate::paths::wide_long;

#[derive(Debug)]
pub enum RenderError {
    /// The file is gone (deleted after the scan).
    Missing,
    /// The file exists but cannot be read now: used by another program, no access, network lost.
    /// The file itself may be intact.
    Unavailable(String),
    /// Cannot be decoded: a broken file or a format without a decoder.
    Broken(String),
    /// The area is over the limit and the decoder cannot downscale.
    TooLarge { width: u32, height: u32 },
    /// The result could not be written.
    Output(String),
}

impl std::fmt::Display for RenderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RenderError::Missing => write!(f, "файл не найден"),
            RenderError::Unavailable(e) => write!(f, "не открывается: {e}"),
            RenderError::Broken(e) => write!(f, "не декодируется: {e}"),
            RenderError::TooLarge { width, height } => write!(f, "слишком большая картинка {width}×{height}"),
            RenderError::Output(e) => write!(f, "не записался результат: {e}"),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct RenderInfo {
    /// Source size with orientation applied.
    pub width: u32,
    pub height: u32,
    pub swapped: bool,
    /// How many times the picture was downscaled while decoding (1 means not at all).
    pub decode_scale: u32,
}

/// Fit mode (section 9.2). "Span" across all monitors is rendered as "fill" for now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fit {
    /// Covers the screen, the excess is cropped evenly around the center.
    Fill,
    /// Fits in whole, with borders of the background color.
    Fit,
    /// Stretches to the screen size without keeping proportions.
    Stretch,
    /// Original size in the center; if the picture is larger than the screen, its edges are cropped.
    Center,
}

impl Fit {
    pub fn from_setting(s: &str) -> Fit {
        match s {
            "fit" => Fit::Fit,
            "stretch" => Fit::Stretch,
            "center" => Fit::Center,
            _ => Fit::Fill,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct RenderOptions {
    pub fit: Fit,
    /// Border color in B, G, R order.
    pub background: [u8; 3],
    pub quality: u8,
    pub max_megapixels: u32,
}

/// `#RRGGBB` in B, G, R order. An invalid string gives black.
pub fn parse_color(s: &str) -> [u8; 3] {
    let hex = |i: usize| s.get(i..i + 2).and_then(|h| u8::from_str_radix(h, 16).ok()).unwrap_or(0);
    if s.len() == 7 && s.starts_with('#') { [hex(5), hex(3), hex(1)] } else { [0, 0, 0] }
}

/// Where on the screen the picture goes and at what size.
#[derive(Debug, PartialEq, Eq)]
struct Placement {
    /// Which part of the source is taken: x, y, width, height.
    crop: (u32, u32, u32, u32),
    /// The size of that part after scaling.
    size: (u32, u32),
    /// The top left corner on the screen.
    offset: (u32, u32),
}

fn place(fit: Fit, sw: u32, sh: u32, w: u32, h: u32) -> Placement {
    let center_crop = |cw: u32, ch: u32| ((sw - cw) / 2, (sh - ch) / 2, cw, ch);
    match fit {
        Fit::Fill => {
            let s = (w as f64 / sw as f64).max(h as f64 / sh as f64);
            let cw = ((w as f64 / s).round() as u32).clamp(1, sw);
            let ch = ((h as f64 / s).round() as u32).clamp(1, sh);
            Placement { crop: center_crop(cw, ch), size: (w, h), offset: (0, 0) }
        }
        Fit::Stretch => Placement { crop: (0, 0, sw, sh), size: (w, h), offset: (0, 0) },
        Fit::Fit => {
            let s = (w as f64 / sw as f64).min(h as f64 / sh as f64);
            let iw = ((sw as f64 * s).round() as u32).clamp(1, w);
            let ih = ((sh as f64 * s).round() as u32).clamp(1, h);
            Placement { crop: (0, 0, sw, sh), size: (iw, ih), offset: ((w - iw) / 2, (h - ih) / 2) }
        }
        Fit::Center => {
            let (cw, ch) = (sw.min(w), sh.min(h));
            Placement { crop: center_crop(cw, ch), size: (cw, ch), offset: ((w - cw) / 2, (h - ch) / 2) }
        }
    }
}

pub struct Wic {
    factory: IWICImagingFactory,
}

impl Wic {
    pub fn new() -> windows::core::Result<Wic> {
        let factory: IWICImagingFactory = unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)? };
        Ok(Wic { factory })
    }

    /// Extensions from section 6.3 that have an installed decoder, with their formats.
    pub fn supported_extensions(&self) -> Vec<(String, u8)> {
        let mut decoder_exts: Vec<String> = Vec::new();
        unsafe {
            let Ok(en): windows::core::Result<IEnumUnknown> =
                self.factory.CreateComponentEnumerator(WICDecoder.0 as u32, WICComponentEnumerateDefault.0 as u32)
            else {
                return default_extensions();
            };
            loop {
                let mut items: [Option<windows::core::IUnknown>; 1] = [None];
                let mut fetched = 0u32;
                if en.Next(&mut items, Some(&mut fetched)).is_err() || fetched == 0 {
                    break;
                }
                let Some(unk) = items[0].take() else { break };
                let Ok(info) = unk.cast::<IWICBitmapCodecInfo>() else { continue };
                let mut len = 0u32;
                let _ = info.GetFileExtensions(&mut [], &mut len);
                if len == 0 {
                    continue;
                }
                let mut buf = vec![0u16; len as usize];
                if info.GetFileExtensions(&mut buf, &mut len).is_err() {
                    continue;
                }
                let s = String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(buf.len())]);
                decoder_exts.extend(s.split(',').map(|e| e.trim().trim_start_matches('.').to_ascii_lowercase()));
            }
        }
        format::EXTENSIONS
            .iter()
            .filter(|(ext, _)| decoder_exts.iter().any(|d| d == ext))
            .map(|(e, f)| (e.to_string(), *f))
            .collect()
    }

    /// Renders a picture in "fill" mode: it covers all of `width`×`height`, the excess is cropped
    /// evenly around the center. The result goes to `out` as a JPEG of the given `quality`.
    pub fn render_fill(&self, src: &Path, width: u32, height: u32, out: &Path, quality: u8, max_megapixels: u32) -> Result<RenderInfo, RenderError> {
        let opts = RenderOptions { fit: Fit::Fill, background: [0, 0, 0], quality, max_megapixels };
        self.render(src, width, height, out, &opts)
    }

    /// Renders a picture at exactly `width`×`height` using `opts.fit` (section 9.2).
    pub fn render(&self, src: &Path, width: u32, height: u32, out: &Path, opts: &RenderOptions) -> Result<RenderInfo, RenderError> {
        unsafe { self.render_inner(src, width, height, out, opts) }
    }

    unsafe fn render_inner(&self, src: &Path, width: u32, height: u32, out: &Path, opts: &RenderOptions) -> Result<RenderInfo, RenderError> {
        let (quality, max_megapixels) = (opts.quality, opts.max_megapixels);
        let f = &self.factory;
        let src_w = wide_long(src);
        let decoder = unsafe { f.CreateDecoderFromFilename(PCWSTR(src_w.as_ptr()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand) }
            .map_err(open_error)?;
        let frame = unsafe { decoder.GetFrame(0) }.map_err(|e| RenderError::Broken(e.message()))?;
        let (mut fw, mut fh) = (0u32, 0u32);
        unsafe { frame.GetSize(&mut fw, &mut fh) }.map_err(|e| RenderError::Broken(e.message()))?;
        if fw == 0 || fh == 0 {
            return Err(RenderError::Broken("нулевой размер".into()));
        }
        let orientation = unsafe { exif_orientation(&frame) };
        let swapped = (5..=8).contains(&orientation);
        let (dw, dh) = if swapped { (fh, fw) } else { (fw, fh) };

        // The scale of the picture on screen. It must not be decoded smaller than this:
        // for "fill" and "stretch" it has to cover the screen, for "fit" it has to fit into it,
        // and "center" shows it at its original size.
        let need = match opts.fit {
            Fit::Fill | Fit::Stretch => (width as f64 / dw as f64).max(height as f64 / dh as f64),
            Fit::Fit => (width as f64 / dw as f64).min(height as f64 / dh as f64),
            Fit::Center => 1.0,
        };
        let mut decode_scale = 1u32;
        let mut source: IWICBitmapSource = frame.cast().map_err(|e| RenderError::Broken(e.message()))?;
        if let Ok(transform) = frame.cast::<IWICBitmapSourceTransform>() {
            for d in [8u32, 4, 2] {
                if (1.0 / d as f64) >= need {
                    if let Some(bmp) = unsafe { self.decode_scaled(&transform, fw, fh, d) } {
                        source = bmp;
                        decode_scale = d;
                    }
                    break;
                }
            }
        }
        if decode_scale == 1 && (fw as u64 * fh as u64) > max_megapixels as u64 * 1_000_000 {
            return Err(RenderError::TooLarge { width: dw, height: dh });
        }

        if orientation > 1 {
            if decode_scale == 1 {
                // Rotation does not read the picture row by row. If it reads from the decoder directly, each such
                // request unpacks the file from the start, and a 4000×3000 photo takes over a minute.
                // So the whole picture is loaded into memory before it is rotated.
                let bmp = unsafe { f.CreateBitmapFromSource(&source, WICBitmapCacheOnLoad) }.map_err(|e| RenderError::Broken(e.message()))?;
                source = bmp.cast().map_err(|e| RenderError::Broken(e.message()))?;
            }
            let rotator = unsafe { f.CreateBitmapFlipRotator() }.map_err(|e| RenderError::Broken(e.message()))?;
            unsafe { rotator.Initialize(&source, exif_transform(orientation)) }.map_err(|e| RenderError::Broken(e.message()))?;
            source = rotator.cast().map_err(|e| RenderError::Broken(e.message()))?;
        }

        let (mut sw, mut sh) = (0u32, 0u32);
        unsafe { source.GetSize(&mut sw, &mut sh) }.map_err(|e| RenderError::Broken(e.message()))?;
        let p = place(opts.fit, sw, sh, width, height);
        let rect = WICRect { X: p.crop.0 as i32, Y: p.crop.1 as i32, Width: p.crop.2 as i32, Height: p.crop.3 as i32 };
        let clipper = unsafe { f.CreateBitmapClipper() }.map_err(|e| RenderError::Broken(e.message()))?;
        unsafe { clipper.Initialize(&source, &rect) }.map_err(|e| RenderError::Broken(e.message()))?;

        let converter = unsafe { f.CreateFormatConverter() }.map_err(|e| RenderError::Broken(e.message()))?;
        unsafe { converter.Initialize(&clipper, &GUID_WICPixelFormat24bppBGR, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut) }
            .map_err(|e| RenderError::Broken(e.message()))?;

        let (iw, ih) = p.size;
        let scaler = unsafe { f.CreateBitmapScaler() }.map_err(|e| RenderError::Broken(e.message()))?;
        unsafe { scaler.Initialize(&converter, iw, ih, WICBitmapInterpolationModeHighQualityCubic) }.map_err(|e| RenderError::Broken(e.message()))?;

        if (iw, ih) == (width, height) {
            unsafe { self.encode_jpeg(&scaler.cast().map_err(|e| RenderError::Broken(e.message()))?, width, height, out, quality) }?;
        } else {
            // The picture is smaller than the screen: put it on a canvas of the background color
            let stride = width as usize * 3;
            let mut canvas = vec![0u8; stride * height as usize];
            for px in canvas.chunks_exact_mut(3) {
                px.copy_from_slice(&opts.background);
            }
            let offset = p.offset.1 as usize * stride + p.offset.0 as usize * 3;
            unsafe { scaler.CopyPixels(std::ptr::null(), stride as u32, &mut canvas[offset..]) }.map_err(|e| RenderError::Broken(e.message()))?;
            self.encode_bgr_to_file(&canvas, width, height, out, quality)?;
        }
        Ok(RenderInfo { width: dw, height: dh, swapped, decode_scale })
    }

    /// Decodes a JPEG straight at 1/d scale. Pixels are copied to memory once.
    unsafe fn decode_scaled(&self, t: &IWICBitmapSourceTransform, fw: u32, fh: u32, d: u32) -> Option<IWICBitmapSource> {
        let (mut w, mut h) = (fw.div_ceil(d), fh.div_ceil(d));
        unsafe { t.GetClosestSize(&mut w, &mut h) }.ok()?;
        if w == 0 || h == 0 || w >= fw {
            return None;
        }
        let mut fmt: GUID = GUID_WICPixelFormat24bppBGR;
        unsafe { t.GetClosestPixelFormat(&mut fmt) }.ok()?;
        let bpp = unsafe { self.bits_per_pixel(&fmt) }?;
        let stride = ((w * bpp).div_ceil(8) + 3) & !3;
        let mut buf = vec![0u8; stride as usize * h as usize];
        unsafe { t.CopyPixels(std::ptr::null(), w, h, &fmt, WICBitmapTransformRotate0, stride, &mut buf) }.ok()?;
        let bmp = unsafe { self.factory.CreateBitmapFromMemory(w, h, &fmt, stride, &buf) }.ok()?;
        bmp.cast().ok()
    }

    unsafe fn bits_per_pixel(&self, fmt: &GUID) -> Option<u32> {
        let info = unsafe { self.factory.CreateComponentInfo(fmt) }.ok()?;
        let pf: IWICPixelFormatInfo = info.cast().ok()?;
        unsafe { pf.GetBitsPerPixel() }.ok()
    }

    unsafe fn encode_jpeg(&self, source: &IWICBitmapSource, width: u32, height: u32, out: &Path, quality: u8) -> Result<(), RenderError> {
        let err = |e: windows::core::Error| RenderError::Output(e.message());
        let f = &self.factory;
        let out_w = wide_long(out);
        let stream = unsafe { f.CreateStream() }.map_err(err)?;
        unsafe { stream.InitializeFromFilename(PCWSTR(out_w.as_ptr()), GENERIC_WRITE.0) }.map_err(err)?;
        let encoder = unsafe { f.CreateEncoder(&GUID_ContainerFormatJpeg, std::ptr::null()) }.map_err(err)?;
        unsafe { encoder.Initialize(&stream, WICBitmapEncoderNoCache) }.map_err(err)?;
        let mut frame: Option<IWICBitmapFrameEncode> = None;
        let mut bag: Option<IPropertyBag2> = None;
        unsafe { encoder.CreateNewFrame(&mut frame, &mut bag) }.map_err(err)?;
        let frame = frame.ok_or_else(|| RenderError::Output("кодировщик не создал кадр".into()))?;
        if let Some(bag) = &bag {
            let mut name: Vec<u16> = "ImageQuality".encode_utf16().chain(Some(0)).collect();
            let prop = PROPBAG2 { pstrName: PWSTR(name.as_mut_ptr()), ..Default::default() };
            let value = VARIANT::from(quality as f32 / 100.0);
            unsafe { bag.Write(1, &prop, &value) }.map_err(err)?;
        }
        unsafe { frame.Initialize(bag.as_ref()) }.map_err(err)?;
        unsafe { frame.SetSize(width, height) }.map_err(err)?;
        let mut fmt = GUID_WICPixelFormat24bppBGR;
        unsafe { frame.SetPixelFormat(&mut fmt) }.map_err(err)?;
        unsafe { frame.WriteSource(source, std::ptr::null()) }.map_err(err)?;
        unsafe { frame.Commit() }.map_err(err)?;
        unsafe { encoder.Commit() }.map_err(err)?;
        Ok(())
    }

    /// Width and height from the header, without decoding pixels, with orientation applied.
    pub fn read_dims(&self, src: &Path) -> Option<(u32, u32, bool)> {
        unsafe {
            let w = wide_long(src);
            let decoder = self.factory.CreateDecoderFromFilename(PCWSTR(w.as_ptr()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand).ok()?;
            let frame = decoder.GetFrame(0).ok()?;
            let (mut fw, mut fh) = (0, 0);
            frame.GetSize(&mut fw, &mut fh).ok()?;
            let swapped = (5..=8).contains(&exif_orientation(&frame));
            Some(if swapped { (fh, fw, true) } else { (fw, fh, false) })
        }
    }

    /// Encodes BGR pixels from memory to a JPEG file. The `bench` tool uses it to create test files.
    pub fn encode_bgr_to_file(&self, pixels: &[u8], width: u32, height: u32, out: &Path, quality: u8) -> Result<(), RenderError> {
        unsafe {
            let bmp = self
                .factory
                .CreateBitmapFromMemory(width, height, &GUID_WICPixelFormat24bppBGR, width * 3, pixels)
                .map_err(|e| RenderError::Output(e.message()))?;
            self.encode_jpeg(&bmp.cast().map_err(|e| RenderError::Output(e.message()))?, width, height, out, quality)
        }
    }
}

/// EXIF tag 274. In JPEG it is in APP1, in TIFF and HEIF directly in the IFD.
unsafe fn exif_orientation(frame: &IWICBitmapFrameDecode) -> u16 {
    let Ok(reader) = (unsafe { frame.GetMetadataQueryReader() }) else { return 1 };
    for name in ["/app1/ifd/{ushort=274}", "/ifd/{ushort=274}"] {
        let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
        let mut value = PROPVARIANT::default();
        if unsafe { reader.GetMetadataByName(PCWSTR(wide.as_ptr()), &mut value) }.is_ok() {
            if let Ok(v) = u16::try_from(&value) {
                if (1..=8).contains(&v) {
                    return v;
                }
            }
        }
    }
    1
}

/// File open error. Codes 0x8007xxxx come from Windows (file in use, no network, no access) and say
/// nothing about the file contents. Only WIC itself calls a file broken, with codes 0x8898xxxx.
fn open_error(e: windows::core::Error) -> RenderError {
    match e.code().0 as u32 {
        // No such file or folder
        0x8007_0002 | 0x8007_0003 => RenderError::Missing,
        c if c >> 16 == 0x8007 => RenderError::Unavailable(e.message()),
        _ => RenderError::Broken(e.message()),
    }
}

/// WIC rotation for an EXIF orientation value. Rotate90 in WIC turns clockwise, and a flip combined
/// with a rotation is applied before it.
fn exif_transform(orientation: u16) -> WICBitmapTransformOptions {
    match orientation {
        2 => WICBitmapTransformFlipHorizontal,
        3 => WICBitmapTransformRotate180,
        4 => WICBitmapTransformFlipVertical,
        5 => WICBitmapTransformOptions(WICBitmapTransformRotate270.0 | WICBitmapTransformFlipHorizontal.0),
        6 => WICBitmapTransformRotate90,
        7 => WICBitmapTransformOptions(WICBitmapTransformRotate90.0 | WICBitmapTransformFlipHorizontal.0),
        8 => WICBitmapTransformRotate270,
        _ => WICBitmapTransformRotate0,
    }
}

fn default_extensions() -> Vec<(String, u8)> {
    format::EXTENSIONS
        .iter()
        .filter(|(_, f)| matches!(*f, format::JPEG | format::PNG | format::BMP | format::GIF | format::TIFF | format::JXR))
        .map(|(e, f)| (e.to_string(), *f))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placement() {
        // A wide picture on a 16:9 screen
        let p = place(Fit::Fill, 4000, 1000, 1920, 1080);
        assert_eq!((p.crop.2, p.crop.3, p.size), (1778, 1000, (1920, 1080)));
        let p = place(Fit::Fit, 4000, 1000, 1920, 1080);
        assert_eq!((p.size, p.offset), ((1920, 480), (0, 300)));
        let p = place(Fit::Center, 800, 600, 1920, 1080);
        assert_eq!((p.crop, p.size, p.offset), ((0, 0, 800, 600), (800, 600), (560, 240)));
        let p = place(Fit::Center, 4000, 3000, 1920, 1080);
        assert_eq!((p.crop, p.offset), ((1040, 960, 1920, 1080), (0, 0)));
        assert_eq!(place(Fit::Stretch, 10, 10, 1920, 1080).size, (1920, 1080));
    }

    /// Inserts an EXIF block with a single tag, orientation, into a JPEG.
    fn with_orientation(jpg: &[u8], o: u8) -> Vec<u8> {
        let mut out = jpg[..2].to_vec();
        out.extend([0xFF, 0xE1, 0, 34]);
        out.extend(b"Exif\0\0MM\0\x2A\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01");
        out.extend([0, o, 0, 0, 0, 0, 0, 0]);
        out.extend(&jpg[2..]);
        out
    }

    fn temp_dir(name: &str) -> std::path::PathBuf {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        let dir = std::env::temp_dir().join(format!("wpm-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    const OPTS: RenderOptions = RenderOptions { fit: Fit::Fill, background: [0, 0, 0], quality: 100, max_megapixels: 200 };

    /// Brightness at the centers of the four quarters of a rendered JPEG: top left, top right, then bottom.
    fn quarters(wic: &Wic, path: &Path, w: u32, h: u32) -> Vec<u32> {
        let mut px = vec![0u8; (w * h * 3) as usize];
        unsafe {
            let name = wide_long(path);
            let dec = wic.factory.CreateDecoderFromFilename(PCWSTR(name.as_ptr()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand).unwrap();
            dec.GetFrame(0).unwrap().CopyPixels(std::ptr::null(), w * 3, &mut px).unwrap();
        }
        let at = |x: u32, y: u32| px[((y * w + x) * 3) as usize] as u32;
        vec![at(w / 4, h / 4), at(3 * w / 4, h / 4), at(w / 4, 3 * h / 4), at(3 * w / 4, 3 * h / 4)]
    }

    #[test]
    fn exif_orientations() {
        let dir = temp_dir("exif");
        let wic = Wic::new().unwrap();
        let (w, h) = (80u32, 40u32);
        // Quarters: 0, 80, 160, 240
        let px: Vec<u8> = (0..h).flat_map(|y| (0..w).flat_map(move |x| [((x / 40 + y / 20 * 2) * 80) as u8; 3])).collect();
        let src = dir.join("src.jpg");
        wic.encode_bgr_to_file(&px, w, h, &src, 100).unwrap();
        let jpg = std::fs::read(&src).unwrap();
        // Which source quarter must end up in each place
        let expected = [[0, 1, 2, 3], [1, 0, 3, 2], [3, 2, 1, 0], [2, 3, 0, 1], [0, 2, 1, 3], [2, 0, 3, 1], [3, 1, 2, 0], [1, 3, 0, 2]];
        for (i, want) in expected.iter().enumerate() {
            let o = i as u8 + 1;
            let (tw, th) = if o > 4 { (h, w) } else { (w, h) };
            let (p, out) = (dir.join(format!("{o}.jpg")), dir.join("out.jpg"));
            std::fs::write(&p, with_orientation(&jpg, o)).unwrap();
            wic.render(&p, tw, th, &out, &OPTS).unwrap();
            let got: Vec<u32> = quarters(&wic, &out, tw, th).iter().map(|v| (v + 40) / 80).collect();
            assert_eq!(got, want.to_vec(), "ориентация {o}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rotated_photo_is_fast() {
        let dir = temp_dir("rotated");
        let wic = Wic::new().unwrap();
        let (w, h) = (1600u32, 1200u32);
        let px: Vec<u8> = (0..w * h * 3).map(|i| (i.wrapping_mul(2_654_435_761) >> 27) as u8 + (i / 30_000) as u8).collect();
        let src = dir.join("src.jpg");
        wic.encode_bgr_to_file(&px, w, h, &src, 90).unwrap();
        std::fs::write(&src, with_orientation(&std::fs::read(&src).unwrap(), 6)).unwrap();
        let started = std::time::Instant::now();
        let info = wic.render(&src, 1280, 720, &dir.join("out.jpg"), &OPTS).unwrap();
        // Without loading into memory this took more than 5 seconds
        assert!(started.elapsed().as_millis() < 2000, "{:?}", started.elapsed());
        assert_eq!((info.width, info.height, info.decode_scale), (h, w, 1));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn locked_file_is_not_broken() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = temp_dir("locked");
        let wic = Wic::new().unwrap();
        let (src, out) = (dir.join("src.jpg"), dir.join("out.jpg"));
        wic.encode_bgr_to_file(&[0; 8 * 8 * 3], 8, 8, &src, 90).unwrap();
        let lock = std::fs::OpenOptions::new().read(true).share_mode(0).open(&src).unwrap();
        assert!(matches!(wic.render(&src, 8, 8, &out, &OPTS), Err(RenderError::Unavailable(_))));
        drop(lock);
        std::fs::write(&src, b"not an image").unwrap();
        assert!(matches!(wic.render(&src, 8, 8, &out, &OPTS), Err(RenderError::Broken(_))));
        assert!(matches!(wic.render(&dir.join("no.jpg"), 8, 8, &out, &OPTS), Err(RenderError::Missing)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn colors() {
        assert_eq!(parse_color("#102030"), [0x30, 0x20, 0x10]);
        assert_eq!(parse_color("red"), [0, 0, 0]);
    }
}
