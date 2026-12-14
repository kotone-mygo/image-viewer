//! EXIF / ICC side metadata used by Orientation and Save As (spec §6.5.3).

use std::path::Path;
use std::sync::Arc;

use img_parts::{ImageEXIF, ImageICC};

use crate::core::{Format, Orientation};

#[derive(Clone, Debug, Default)]
pub struct SourceMetadata {
    pub orientation: Orientation,
    pub icc: Option<Arc<[u8]>>,
    /// Raw EXIF TIFF block, without the `Exif\0\0` prefix.
    pub exif: Option<Arc<[u8]>>,
}

pub fn read_metadata(path: &Path, format: Format) -> SourceMetadata {
    let mut meta = SourceMetadata::default();

    if matches!(format, Format::Jpeg | Format::Png | Format::WebP) {
        // ICC and EXIF live in the container header; reading a 100 MP file
        // twice just to find them was the second full read per open (ADR-0009).
        const HEADER_LIMIT: u64 = 2 * 1024 * 1024;
        if let Ok(bytes) = read_prefix(path, HEADER_LIMIT) {
            let bytes = img_parts::Bytes::from(bytes);
            let (icc, exif) = match format {
                Format::Jpeg => img_parts::jpeg::Jpeg::from_bytes(bytes)
                    .map(|img| (img.icc_profile(), img.exif()))
                    .unwrap_or((None, None)),
                Format::Png => img_parts::png::Png::from_bytes(bytes)
                    .map(|img| (img.icc_profile(), img.exif()))
                    .unwrap_or((None, None)),
                _ => img_parts::webp::WebP::from_bytes(bytes)
                    .map(|img| (img.icc_profile(), img.exif()))
                    .unwrap_or((None, None)),
            };
            meta.icc = icc.map(|b| Arc::from(b.as_ref()));
            meta.exif = exif.map(|b| Arc::from(b.as_ref()));
        }
    }

    if let Some(exif) = read_exif(path) {
        meta.orientation = exif
            .get_field(exif::Tag::Orientation, exif::In::PRIMARY)
            .and_then(|field| field.value.get_uint(0))
            .map(|value| Orientation::from_exif(value as u16))
            .unwrap_or(Orientation::Normal);
        if meta.exif.is_none() {
            meta.exif = Some(Arc::from(exif.buf()));
        }
    }

    meta
}

fn read_exif(path: &Path) -> Option<exif::Exif> {
    let file = std::fs::File::open(path).ok()?;
    let mut reader = std::io::BufReader::new(file);
    exif::Reader::new().read_from_container(&mut reader).ok()
}

fn read_prefix(path: &Path, limit: u64) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let file = std::fs::File::open(path)?;
    let mut bytes = Vec::new();
    file.take(limit).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// Normalized TIFF block for Save As: Orientation = 1, pixel dimensions
/// updated, and the IFD1 thumbnail chain disconnected (spec §6.5.3).
pub fn normalize_exif(exif: &[u8], width: u32, height: u32) -> Vec<u8> {
    let mut buf = exif.to_vec();
    if buf.len() < 8 || !(buf.starts_with(b"II") || buf.starts_with(b"MM")) {
        return buf;
    }
    let little = buf.starts_with(b"II");
    let read_u16 = |buf: &[u8], off: usize| -> Option<u16> {
        let b = buf.get(off..off + 2)?;
        Some(if little {
            u16::from_le_bytes([b[0], b[1]])
        } else {
            u16::from_be_bytes([b[0], b[1]])
        })
    };
    let read_u32 = |buf: &[u8], off: usize| -> Option<u32> {
        let b = buf.get(off..off + 4)?;
        Some(if little {
            u32::from_le_bytes([b[0], b[1], b[2], b[3]])
        } else {
            u32::from_be_bytes([b[0], b[1], b[2], b[3]])
        })
    };
    let write_u32 = |buf: &mut [u8], off: usize, value: u32| {
        if off + 4 <= buf.len() {
            let bytes = if little {
                value.to_le_bytes()
            } else {
                value.to_be_bytes()
            };
            buf[off..off + 4].copy_from_slice(&bytes);
        }
    };
    let write_scalar = |buf: &mut [u8], off: usize, ty: u16, value: u32| {
        if ty == 3 && off + 2 <= buf.len() {
            let v = value.min(u16::MAX as u32) as u16;
            let bytes = if little {
                v.to_le_bytes()
            } else {
                v.to_be_bytes()
            };
            buf[off..off + 2].copy_from_slice(&bytes);
        } else if ty == 4 && off + 4 <= buf.len() {
            write_u32(buf, off, value);
        }
    };

    const ORIENTATION: u16 = 0x0112;
    const EXIF_IFD: u16 = 0x8769;
    const PIXEL_X: u16 = 0xA002;
    const PIXEL_Y: u16 = 0xA003;

    let Some(ifd0) = read_u32(&buf, 4).map(|v| v as usize) else {
        return buf;
    };
    let Some(ifd0_count) = read_u16(&buf, ifd0) else {
        return buf;
    };
    let mut exif_ifd = None;
    for i in 0..ifd0_count as usize {
        let off = ifd0 + 2 + i * 12;
        let Some(tag) = read_u16(&buf, off) else {
            break;
        };
        let Some(ty) = read_u16(&buf, off + 2) else {
            break;
        };
        match tag {
            ORIENTATION => write_scalar(&mut buf, off + 8, ty, 1),
            EXIF_IFD => {
                if ty == 4 {
                    exif_ifd = read_u32(&buf, off + 8).map(|v| v as usize);
                } else if ty == 3 {
                    exif_ifd = read_u16(&buf, off + 8).map(usize::from);
                }
            }
            _ => {}
        }
    }
    if let Some(ifd) = exif_ifd {
        if let Some(count) = read_u16(&buf, ifd) {
            for i in 0..count as usize {
                let off = ifd + 2 + i * 12;
                let Some(tag) = read_u16(&buf, off) else {
                    break;
                };
                let Some(ty) = read_u16(&buf, off + 2) else {
                    break;
                };
                match tag {
                    PIXEL_X => write_scalar(&mut buf, off + 8, ty, width),
                    PIXEL_Y => write_scalar(&mut buf, off + 8, ty, height),
                    _ => {}
                }
            }
        }
    }
    // Disconnect IFD1 (the embedded thumbnail) so viewers do not show stale
    // bytes left in the block (spec §6.5.3).
    let next_ptr = ifd0 + 2 + ifd0_count as usize * 12;
    write_u32(&mut buf, next_ptr, 0);
    buf
}

#[cfg(test)]
mod tests {
    use super::normalize_exif;

    fn tiny_exif_little(width: u32, height: u32, orientation: u16) -> Vec<u8> {
        let mut buf = Vec::new();
        buf.extend_from_slice(b"II*\0");
        buf.extend_from_slice(&8u32.to_le_bytes());
        // IFD0: Orientation + ExifIFDPointer.
        buf.extend_from_slice(&2u16.to_le_bytes());
        buf.extend_from_slice(&0x0112u16.to_le_bytes());
        buf.extend_from_slice(&3u16.to_le_bytes());
        buf.extend_from_slice(&1u32.to_le_bytes());
        buf.extend_from_slice(&orientation.to_le_bytes());
        buf.extend_from_slice(&[0, 0]);
        buf.extend_from_slice(&0x8769u16.to_le_bytes());
        buf.extend_from_slice(&4u16.to_le_bytes());
        buf.extend_from_slice(&1u32.to_le_bytes());
        buf.extend_from_slice(&38u32.to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes()); // next IFD (IFD1)
                                                    // Exif sub-IFD at 38: PixelXDimension + PixelYDimension.
        buf.extend_from_slice(&2u16.to_le_bytes());
        buf.extend_from_slice(&0xA002u16.to_le_bytes());
        buf.extend_from_slice(&4u16.to_le_bytes());
        buf.extend_from_slice(&1u32.to_le_bytes());
        buf.extend_from_slice(&width.to_le_bytes());
        buf.extend_from_slice(&0xA003u16.to_le_bytes());
        buf.extend_from_slice(&4u16.to_le_bytes());
        buf.extend_from_slice(&1u32.to_le_bytes());
        buf.extend_from_slice(&height.to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf
    }

    #[test]
    fn normalizes_orientation_dimensions_and_ifd1() {
        let exif = tiny_exif_little(4000, 3000, 6);
        let out = normalize_exif(&exif, 3000, 4000);
        // Orientation value at offset 8 + 2 + 12*0 + 8 = 18.
        assert_eq!(u16::from_le_bytes([out[18], out[19]]), 1);
        // PixelX value inside the Exif IFD at 38 + 2 + 8 = 48.
        assert_eq!(u32::from_le_bytes(out[48..52].try_into().unwrap()), 3000);
        // PixelY value at 38 + 2 + 12 + 8 = 60.
        assert_eq!(u32::from_le_bytes(out[60..64].try_into().unwrap()), 4000);
        // IFD0 next pointer at 8 + 2 + 2*12 = 34.
        assert_eq!(u32::from_le_bytes(out[34..38].try_into().unwrap()), 0);
    }

    #[test]
    fn short_exif_is_returned_unchanged() {
        assert_eq!(normalize_exif(b"II", 1, 1), b"II".to_vec());
    }
}
