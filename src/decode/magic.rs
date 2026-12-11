//! Magic-byte sniffing for the v1 registry and the directory filter (§4.2).

use crate::core::Format;

pub fn magic_format(head: &[u8]) -> Option<Format> {
    if head.len() < 2 {
        return None;
    }
    // JPEG: SOI followed by any marker.
    if head.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some(Format::Jpeg);
    }
    if head.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some(Format::Png);
    }
    if head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a") {
        return Some(Format::Gif);
    }
    if head.len() >= 12 && head.starts_with(b"RIFF") {
        match &head[8..12] {
            b"WEBP" => return Some(Format::WebP),
            b"AVI " => return Some(Format::Video),
            _ => {}
        }
    }
    if head.starts_with(b"BM") && head.len() >= 14 {
        return Some(Format::Bmp);
    }
    if head.starts_with(b"II*\0") || head.starts_with(b"MM\0*") {
        return Some(Format::Tiff);
    }
    if head.starts_with(b"\0\0\x01\0") {
        return Some(Format::Ico);
    }
    if head.starts_with(b"qoif") {
        return Some(Format::Qoi);
    }
    if head.starts_with(&[0xFF, 0x0A]) {
        return Some(Format::Jxl);
    }
    if head.len() >= 12 && &head[4..8] == b"JXL " {
        return Some(Format::Jxl);
    }
    if head.starts_with(b"%PDF") {
        return Some(Format::Pdf);
    }
    if head.starts_with(b"8BPS") {
        return Some(Format::Psd);
    }
    if head.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
        return Some(Format::Video);
    }
    // `.svgz` (gzip) has no signature of its own; the extension confirms it.
    if head.starts_with(&[0x1F, 0x8B]) {
        return Some(Format::Svg);
    }
    if head.len() >= 4 && head[0..3] == [0, 0, 1] {
        return Some(Format::Video);
    }
    if head.starts_with(b"FLV") {
        return Some(Format::Video);
    }
    if head.len() >= 12 && &head[4..8] == b"ftyp" {
        let brand = &head[8..12];
        return Some(match brand {
            b"avif" | b"avis" => Format::Avif,
            b"heic" | b"heix" | b"hevc" | b"hevx" | b"mif1" | b"msf1" => Format::Heic,
            b"crx " => Format::Raw,
            _ => Format::Video,
        });
    }
    if looks_like_svg(head) {
        return Some(Format::Svg);
    }
    None
}

/// The extension names an image whose magic must still be plausible. Future
/// formats are not magic-checked beyond their container (spec §5.3).
pub fn magic_matches(ext: Format, magic: Option<Format>) -> bool {
    // RAW uses a byte probe at open time, never magic at scan time (§5.3).
    if ext == Format::Raw {
        return true;
    }
    let Some(magic) = magic else {
        return false;
    };
    if magic == ext || magic.is_v1() {
        return true;
    }
    matches!(
        (ext, magic),
        (Format::Raw, Format::Tiff)
            | (Format::Heic, Format::Avif)
            | (Format::Jxl, Format::Jxl)
            | (Format::Svg, Format::Svg)
            | (Format::Pdf, Format::Pdf)
            | (Format::Psd, Format::Psd)
            | (Format::Avif, Format::Avif)
            | (Format::Video, Format::Video)
    )
}

fn looks_like_svg(head: &[u8]) -> bool {
    let text = String::from_utf8_lossy(head);
    let text = text.trim_start_matches('\u{feff}').trim_start();
    if !(text.starts_with("<?xml")
        || text.starts_with("<svg")
        || text.starts_with("<!DOCTYPE svg")
        || text.starts_with("<!--"))
    {
        return false;
    }
    text.to_ascii_lowercase().contains("<svg")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_signatures() {
        assert_eq!(magic_format(&[0xFF, 0xD8, 0xFF, 0xE0]), Some(Format::Jpeg));
        assert_eq!(magic_format(b"\x89PNG\r\n\x1a\n...."), Some(Format::Png));
        assert_eq!(magic_format(b"GIF89a....."), Some(Format::Gif));
        assert_eq!(magic_format(b"RIFF\0\0\0\0WEBPVP8 "), Some(Format::WebP));
        assert_eq!(magic_format(b"II*\0....."), Some(Format::Tiff));
        assert_eq!(magic_format(b"qoif\0\0\0\0"), Some(Format::Qoi));
        assert_eq!(magic_format(b"%PDF-1.7"), Some(Format::Pdf));
        assert_eq!(magic_format(b"8BPS\0\x01"), Some(Format::Psd));
        assert_eq!(magic_format(b"<svg xmlns=\"...\">"), Some(Format::Svg));
        assert_eq!(
            magic_format(b"\0\0\0\x18ftypavif\0\0\0\0"),
            Some(Format::Avif)
        );
        assert_eq!(
            magic_format(b"\0\0\0\x18ftypheic\0\0\0\0"),
            Some(Format::Heic)
        );
        assert_eq!(
            magic_format(b"\0\0\0\x18ftypisom\0\0\0\0"),
            Some(Format::Video)
        );
        assert_eq!(magic_format(b"not an image"), None);
    }

    #[test]
    fn future_format_extensions_stay_listed() {
        assert!(magic_matches(Format::Jxl, Some(Format::Jxl)));
        assert!(magic_matches(Format::Raw, Some(Format::Tiff)));
        assert!(magic_matches(Format::Raw, None));
        assert!(magic_matches(Format::Heic, Some(Format::Avif)));
        assert!(magic_matches(Format::Svg, Some(Format::Svg)));
        assert!(!magic_matches(Format::Svg, None));
        assert!(!magic_matches(Format::Jpeg, None));
        assert!(!magic_matches(Format::Png, Some(Format::Video)));
        assert!(magic_matches(Format::Jpeg, Some(Format::Png)));
    }

    #[test]
    fn svgz_is_a_gzip_signature() {
        assert_eq!(magic_format(&[0x1F, 0x8B, 0x08, 0x00]), Some(Format::Svg));
    }
}
