//! Binary file inspection — format detection via `file-format` enriched with safe header metadata
//! (ELF, PE, Mach-O, WebAssembly, Java class, PDF, SQLite, ZIP, GZIP, PNG, JPEG, GIF) and a hex header preview.

use std::fmt::Write as _;

use file_format::{FileFormat, Kind};

const HEX_PREVIEW_BYTES: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BinaryDetail {
    pub key: &'static str,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BinaryInfo {
    /// Human-readable format name (e.g. "Executable and Linkable Format").
    pub name: String,
    /// Short name when defined (e.g. "ELF", "PDF", "ZIP").
    pub short_name: Option<String>,
    /// MIME media type (e.g. "application/pdf", "application/octet-stream").
    pub media_type: String,
    /// Usual file extension for this format (without leading dot).
    pub extension: String,
    /// Broad category key (`archive`, `audio`, `compressed`, `database`, `document`, `ebook`,
    /// `executable`, `font`, `formula`, `geospatial`, `image`, `metadata`, `model`, `other`,
    /// `package`, `playlist`, `presentation`, `rom`, `spreadsheet`, `subtitle`, `video`).
    pub category: &'static str,
    /// One-line `file`-style summary combining format name and parsed header attributes.
    pub summary: String,
    /// Structured format-specific header attributes.
    pub details: Vec<BinaryDetail>,
    /// Hex + ASCII dump of the first up to 64 bytes.
    pub hex_preview: String,
}

pub fn inspect(data: &[u8]) -> BinaryInfo {
    let fmt = FileFormat::from_bytes(data);
    let name = fmt.name().to_owned();
    let short_name = fmt.short_name().map(str::to_owned);
    let media_type = fmt.media_type().to_owned();
    let extension = fmt.extension().to_owned();
    let category = kind_key(fmt.kind());

    let mut details = Vec::new();
    parse_details(data, fmt, &mut details);

    let mut summary = match short_name.as_deref() {
        Some(short) if !name.contains(short) => format!("{name} ({short})"),
        _ => name.clone(),
    };
    for d in &details {
        let _ = write!(summary, ", {}", d.value);
    }

    BinaryInfo {
        name,
        short_name,
        media_type,
        extension,
        category,
        summary,
        details,
        hex_preview: format_hex_preview(data),
    }
}

fn kind_key(kind: Kind) -> &'static str {
    match kind {
        Kind::Archive => "archive",
        Kind::Audio => "audio",
        Kind::Compressed => "compressed",
        Kind::Database => "database",
        Kind::Document => "document",
        Kind::Ebook => "ebook",
        Kind::Executable => "executable",
        Kind::Font => "font",
        Kind::Formula => "formula",
        Kind::Geospatial => "geospatial",
        Kind::Image => "image",
        Kind::Metadata => "metadata",
        Kind::Model => "model",
        Kind::Other => "other",
        Kind::Package => "package",
        Kind::Playlist => "playlist",
        Kind::Presentation => "presentation",
        Kind::Rom => "rom",
        Kind::Spreadsheet => "spreadsheet",
        Kind::Subtitle => "subtitle",
        Kind::Video => "video",
        _ => "other",
    }
}

fn push(out: &mut Vec<BinaryDetail>, key: &'static str, value: impl Into<String>) {
    let value = value.into();
    if !value.is_empty() {
        out.push(BinaryDetail { key, value });
    }
}

fn parse_details(data: &[u8], fmt: FileFormat, out: &mut Vec<BinaryDetail>) {
    if parse_elf(data, out)
        || parse_pe(data, out)
        || parse_macho(data, fmt, out)
        || parse_java_class(data, fmt, out)
        || parse_wasm(data, out)
        || parse_pdf(data, out)
        || parse_sqlite(data, out)
        || parse_png(data, out)
        || parse_jpeg(data, out)
        || parse_gif(data, out)
        || parse_gzip(data, out)
    {
        return;
    }
    let _ = parse_zip(data, out);
}

fn read_u16_le(data: &[u8], offset: usize) -> Option<u16> {
    let bytes: [u8; 2] = data.get(offset..offset + 2)?.try_into().ok()?;
    Some(u16::from_le_bytes(bytes))
}

fn read_u16_be(data: &[u8], offset: usize) -> Option<u16> {
    let bytes: [u8; 2] = data.get(offset..offset + 2)?.try_into().ok()?;
    Some(u16::from_be_bytes(bytes))
}

fn read_u32_le(data: &[u8], offset: usize) -> Option<u32> {
    let bytes: [u8; 4] = data.get(offset..offset + 4)?.try_into().ok()?;
    Some(u32::from_le_bytes(bytes))
}

fn read_u32_be(data: &[u8], offset: usize) -> Option<u32> {
    let bytes: [u8; 4] = data.get(offset..offset + 4)?.try_into().ok()?;
    Some(u32::from_be_bytes(bytes))
}

fn parse_elf(data: &[u8], out: &mut Vec<BinaryDetail>) -> bool {
    if !data.starts_with(b"\x7fELF") || data.len() < 20 {
        return false;
    }
    let bitness = match data[4] {
        1 => Some("32-bit"),
        2 => Some("64-bit"),
        _ => None,
    };
    let little = match data[5] {
        1 => Some(true),
        2 => Some(false),
        _ => None,
    };
    if let Some(b) = bitness {
        push(out, "bitness", b);
    }
    if let Some(le) = little {
        push(out, "endianness", if le { "LSB" } else { "MSB" });
    }
    if let Some(le) = little {
        let read16 = |off| if le { read_u16_le(data, off) } else { read_u16_be(data, off) };
        if let Some(kind) = read16(16) {
            let label = match kind {
                1 => Some("relocatable"),
                2 => Some("executable"),
                3 => Some("shared object"),
                4 => Some("core file"),
                _ => None,
            };
            if let Some(label) = label {
                push(out, "type", label);
            }
        }
        if let Some(machine) = read16(18) {
            let arch = match machine {
                0x03 => Some("x86"),
                0x08 => Some("MIPS"),
                0x14 => Some("PowerPC"),
                0x15 => Some("PowerPC64"),
                0x16 => Some("s390x"),
                0x28 => Some("ARM"),
                0x2B => Some("SPARC v9"),
                0x3E => Some("x86-64"),
                0xB7 => Some("ARM64"),
                0xF3 => Some("RISC-V"),
                0x102 => Some("LoongArch"),
                _ => None,
            };
            if let Some(arch) = arch {
                push(out, "arch", arch);
            }
        }
    }
    true
}

fn parse_pe(data: &[u8], out: &mut Vec<BinaryDetail>) -> bool {
    if !data.starts_with(b"MZ") || data.len() < 0x40 {
        return false;
    }
    let Some(pe_off) = read_u32_le(data, 0x3C).map(|v| v as usize) else {
        return false;
    };
    if data.get(pe_off..pe_off + 4) != Some(b"PE\0\0") || data.len() < pe_off + 24 {
        return false;
    }
    let machine = read_u16_le(data, pe_off + 4).unwrap_or(0);
    let characteristics = read_u16_le(data, pe_off + 22).unwrap_or(0);
    let opt_off = pe_off + 24;
    let opt_magic = read_u16_le(data, opt_off);

    let pe_kind = match opt_magic {
        Some(0x10B) => Some("PE32"),
        Some(0x20B) => Some("PE32+ (64-bit)"),
        _ => None,
    };
    let is_dll = characteristics & 0x2000 != 0;
    let role = if is_dll { "DLL" } else { "executable" };
    match pe_kind {
        Some(k) => push(out, "type", format!("{k} {role}")),
        None => push(out, "type", role),
    }

    let arch = match machine {
        0x014C => Some("x86"),
        0x8664 => Some("x86-64"),
        0xAA64 => Some("ARM64"),
        0x01C0 | 0x01C4 => Some("ARM"),
        0x0200 => Some("IA-64"),
        _ => None,
    };
    if let Some(arch) = arch {
        push(out, "arch", arch);
    }

    // Subsystem sits at optional-header offset +68 in both PE32 and PE32+.
    if matches!(opt_magic, Some(0x10B | 0x20B))
        && let Some(subsys) = read_u16_le(data, opt_off + 68)
    {
        let label = match subsys {
            1 => Some("Native"),
            2 => Some("Windows GUI"),
            3 => Some("Windows console"),
            10..=13 => Some("EFI"),
            _ => None,
        };
        if let Some(label) = label {
            push(out, "subsystem", label);
        }
    }
    true
}

fn macho_arch(cpu: u32) -> Option<&'static str> {
    match cpu {
        0x0000_0007 => Some("x86"),
        0x0100_0007 => Some("x86-64"),
        0x0000_000C => Some("ARM"),
        0x0100_000C => Some("ARM64"),
        0x0200_000C => Some("ARM64_32"),
        0x0000_0012 => Some("PowerPC"),
        0x0100_0012 => Some("PowerPC64"),
        _ => None,
    }
}

fn parse_macho(data: &[u8], fmt: FileFormat, out: &mut Vec<BinaryDetail>) -> bool {
    if data.len() < 16 {
        return false;
    }
    let magic = read_u32_be(data, 0).unwrap_or(0);
    // Single-architecture Mach-O headers.
    let single = match magic {
        0xFEED_FACE => Some(("32-bit", false)),
        0xCEFA_EDFE => Some(("32-bit", true)),
        0xFEED_FACF => Some(("64-bit", false)),
        0xCFFA_EDFE => Some(("64-bit", true)),
        _ => None,
    };
    if let Some((bitness, le)) = single {
        push(out, "bitness", bitness);
        push(out, "endianness", if le { "LSB" } else { "MSB" });
        let read32 = |off| if le { read_u32_le(data, off) } else { read_u32_be(data, off) };
        if let Some(cpu) = read32(4).and_then(macho_arch) {
            push(out, "arch", cpu);
        }
        if let Some(ft) = read32(12) {
            let label = match ft {
                1 => Some("object"),
                2 => Some("executable"),
                6 => Some("shared library"),
                8 => Some("bundle"),
                4 => Some("core file"),
                10 => Some("dSYM"),
                _ => None,
            };
            if let Some(label) = label {
                push(out, "type", label);
            }
        }
        return true;
    }
    // Universal (Fat) Mach-O binary (`0xCAFEBABE`, big-endian header). Exclude Java class files which share the magic.
    if magic == 0xCAFE_BABE && fmt != FileFormat::JavaClass {
        let count = read_u32_be(data, 4).unwrap_or(0) as usize;
        if (1..=16).contains(&count) && data.len() >= 8 + count * 20 {
            let mut arches = Vec::new();
            for i in 0..count {
                if let Some(cpu) = read_u32_be(data, 8 + i * 20).and_then(macho_arch)
                    && !arches.contains(&cpu)
                {
                    arches.push(cpu);
                }
            }
            if !arches.is_empty() {
                push(out, "architectures", arches.join(", "));
                return true;
            }
        }
    }
    false
}

fn parse_java_class(data: &[u8], fmt: FileFormat, out: &mut Vec<BinaryDetail>) -> bool {
    if fmt != FileFormat::JavaClass || !data.starts_with(&[0xCA, 0xFE, 0xBA, 0xBE]) || data.len() < 8 {
        return false;
    }
    let minor = read_u16_be(data, 4).unwrap_or(0);
    let major = read_u16_be(data, 6).unwrap_or(0);
    let label = if major >= 49 {
        format!("{major}.{minor} (Java {})", major - 44)
    } else if major == 45 {
        format!("{major}.{minor} (Java 1.1)")
    } else {
        format!("{major}.{minor}")
    };
    push(out, "version", label);
    true
}

fn parse_wasm(data: &[u8], out: &mut Vec<BinaryDetail>) -> bool {
    if !data.starts_with(b"\0asm") || data.len() < 8 {
        return false;
    }
    if let Some(ver) = read_u32_le(data, 4) {
        push(out, "version", format!("v{ver}"));
    }
    true
}

fn parse_pdf(data: &[u8], out: &mut Vec<BinaryDetail>) -> bool {
    if !data.starts_with(b"%PDF-") {
        return false;
    }
    let head = &data[5..data.len().min(16)];
    let end = head.iter().position(|&b| !b.is_ascii_digit() && b != b'.').unwrap_or(head.len());
    if end > 0
        && let Ok(ver) = std::str::from_utf8(&head[..end])
    {
        push(out, "version", format!("PDF {ver}"));
    }
    // Check tail (and head) for `/Encrypt` dictionary reference without scanning huge bodies.
    let tail_start = data.len().saturating_sub(65_536);
    let has_encrypt = memchr::memmem::find(&data[tail_start..], b"/Encrypt").is_some()
        || memchr::memmem::find(&data[..data.len().min(65_536)], b"/Encrypt").is_some();
    if has_encrypt {
        push(out, "encrypted", "yes");
    }
    true
}

fn parse_sqlite(data: &[u8], out: &mut Vec<BinaryDetail>) -> bool {
    if !data.starts_with(b"SQLite format 3\0") || data.len() < 60 {
        return false;
    }
    if let Some(raw_page) = read_u16_be(data, 16) {
        let page_size: u32 = if raw_page == 1 { 65_536 } else { u32::from(raw_page) };
        if page_size >= 512 {
            push(out, "pageSize", format!("{page_size} bytes"));
        }
    }
    if let Some(enc) = read_u32_be(data, 56) {
        let label = match enc {
            1 => Some("UTF-8"),
            2 => Some("UTF-16LE"),
            3 => Some("UTF-16BE"),
            _ => None,
        };
        if let Some(label) = label {
            push(out, "encoding", label);
        }
    }
    true
}

fn parse_png(data: &[u8], out: &mut Vec<BinaryDetail>) -> bool {
    if !data.starts_with(b"\x89PNG\r\n\x1a\n") || data.len() < 26 || &data[12..16] != b"IHDR" {
        return false;
    }
    if let (Some(w), Some(h)) = (read_u32_be(data, 16), read_u32_be(data, 20)) {
        push(out, "dimensions", format!("{w} × {h}"));
    }
    let depth = data[24];
    let color = match data[25] {
        0 => Some("Grayscale"),
        2 => Some("RGB"),
        3 => Some("Indexed"),
        4 => Some("Grayscale+Alpha"),
        6 => Some("RGBA"),
        _ => None,
    };
    push(out, "bitDepth", format!("{depth}-bit"));
    if let Some(color) = color {
        push(out, "colorType", color);
    }
    true
}

fn parse_jpeg(data: &[u8], out: &mut Vec<BinaryDetail>) -> bool {
    if !data.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return false;
    }
    // Scan JPEG markers until a Start-Of-Frame segment (SOF0..SOF3) provides image dimensions.
    let mut i = 2;
    let limit = data.len().min(65_536);
    while i + 4 < limit {
        if data[i] != 0xFF {
            break;
        }
        while i < limit && data[i] == 0xFF {
            i += 1;
        }
        if i >= limit {
            break;
        }
        let marker = data[i];
        i += 1;
        // Standalone markers with no length field (RST, SOI, EOI, TEM).
        if matches!(marker, 0x01 | 0xD0..=0xD9) {
            continue;
        }
        let Some(len) = read_u16_be(data, i).map(|v| v as usize) else {
            break;
        };
        if len < 2 || i + len > limit {
            break;
        }
        if matches!(marker, 0xC0..=0xC3)
            && len >= 7
            && let (Some(h), Some(w)) = (read_u16_be(data, i + 3), read_u16_be(data, i + 5))
        {
            push(out, "dimensions", format!("{w} × {h}"));
            return true;
        }
        i += len;
    }
    false
}

fn parse_gif(data: &[u8], out: &mut Vec<BinaryDetail>) -> bool {
    if !(data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a")) || data.len() < 10 {
        return false;
    }
    let ver = if data.starts_with(b"GIF89a") { "89a" } else { "87a" };
    push(out, "version", format!("GIF {ver}"));
    if let (Some(w), Some(h)) = (read_u16_le(data, 6), read_u16_le(data, 8)) {
        push(out, "dimensions", format!("{w} × {h}"));
    }
    true
}

fn parse_gzip(data: &[u8], out: &mut Vec<BinaryDetail>) -> bool {
    if !data.starts_with(&[0x1F, 0x8B, 0x08]) || data.len() < 10 {
        return false;
    }
    let flags = data[3];
    let mut pos = 10;
    // Skip optional FEXTRA field before FNAME.
    if flags & 0x04 != 0 {
        let Some(xlen) = read_u16_le(data, pos).map(|v| v as usize) else {
            return true;
        };
        pos = pos.saturating_add(2).saturating_add(xlen);
    }
    if flags & 0x08 != 0 && pos < data.len() {
        let rest = &data[pos..data.len().min(pos + 256)];
        if let Some(nul) = rest.iter().position(|&b| b == 0) {
            let name = String::from_utf8_lossy(&rest[..nul]);
            let clean: String = name.chars().filter(|c| !c.is_control()).collect();
            if !clean.is_empty() {
                push(out, "originalName", clean);
            }
        }
    }
    true
}

fn parse_zip(data: &[u8], out: &mut Vec<BinaryDetail>) -> bool {
    if !data.starts_with(b"PK\x03\x04") || data.len() < 22 {
        return false;
    }
    // Search backward for End of Central Directory signature (`PK\x05\x06`) within the max comment window.
    let start = data.len().saturating_sub(65_557);
    let tail = &data[start..];
    if let Some(rel) = memchr::memmem::rfind(tail, b"PK\x05\x06")
        && rel + 22 <= tail.len()
        && let Some(entries) = read_u16_le(tail, rel + 10)
    {
        push(out, "entries", entries.to_string());
        return true;
    }
    false
}

fn format_hex_preview(data: &[u8]) -> String {
    let slice = &data[..data.len().min(HEX_PREVIEW_BYTES)];
    if slice.is_empty() {
        return String::new();
    }
    let mut out = String::new();
    for (row, chunk) in slice.chunks(16).enumerate() {
        if row > 0 {
            out.push('\n');
        }
        let _ = write!(out, "{:04x}: ", row * 16);
        for i in 0..16 {
            if i == 8 {
                out.push(' ');
            }
            if let Some(&b) = chunk.get(i) {
                let _ = write!(out, "{b:02x} ");
            } else {
                out.push_str("   ");
            }
        }
        out.push_str(" |");
        for &b in chunk {
            let ch = if (0x20..=0x7E).contains(&b) { b as char } else { '.' };
            out.push(ch);
        }
        out.push('|');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::inspect;

    #[test]
    fn elf_header_reports_arch_and_type() {
        let mut elf = [0u8; 64];
        elf[0..4].copy_from_slice(b"\x7fELF");
        elf[4] = 2; // 64-bit
        elf[5] = 1; // LSB
        elf[6] = 1; // version
        elf[16..18].copy_from_slice(&2u16.to_le_bytes()); // ET_EXEC
        elf[18..20].copy_from_slice(&0x3Eu16.to_le_bytes()); // x86-64
        let info = inspect(&elf);
        assert_eq!(info.category, "executable");
        assert!(info.summary.contains("64-bit") && info.summary.contains("x86-64") && info.summary.contains("executable"), "{}", info.summary);
        assert!(info.hex_preview.starts_with("0000: 7f 45 4c 46"));
    }

    #[test]
    fn pe32_plus_console_executable_is_parsed() {
        let mut pe = vec![0u8; 0x120];
        pe[0..2].copy_from_slice(b"MZ");
        pe[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        pe[0x80..0x84].copy_from_slice(b"PE\0\0");
        pe[0x84..0x86].copy_from_slice(&0x8664u16.to_le_bytes()); // x86-64
        pe[0x98..0x9A].copy_from_slice(&0x20Bu16.to_le_bytes()); // PE32+
        pe[0x98 + 68..0x98 + 70].copy_from_slice(&3u16.to_le_bytes()); // Windows console
        let info = inspect(&pe);
        assert_eq!(info.category, "executable");
        assert!(info.summary.contains("PE32+ (64-bit) executable"), "{}", info.summary);
        assert!(info.summary.contains("x86-64") && info.summary.contains("Windows console"), "{}", info.summary);
    }

    #[test]
    fn pdf_and_sqlite_and_wasm_headers_are_parsed() {
        let pdf = inspect(b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n/Encrypt 1 0 R\n%%EOF");
        assert_eq!(pdf.media_type, "application/pdf");
        assert!(pdf.summary.contains("PDF 1.7"), "{}", pdf.summary);
        assert!(pdf.details.iter().any(|d| d.key == "encrypted" && d.value == "yes"));

        let mut sqlite = [0u8; 100];
        sqlite[0..16].copy_from_slice(b"SQLite format 3\0");
        sqlite[16..18].copy_from_slice(&4096u16.to_be_bytes());
        sqlite[56..60].copy_from_slice(&1u32.to_be_bytes());
        let db = inspect(&sqlite);
        assert_eq!(db.category, "database");
        assert!(db.summary.contains("4096 bytes") && db.summary.contains("UTF-8"), "{}", db.summary);

        let wasm = inspect(b"\0asm\x01\x00\x00\x00");
        assert_eq!(wasm.media_type, "application/wasm");
        assert!(wasm.summary.contains("v1"), "{}", wasm.summary);
    }

    #[test]
    fn png_and_gzip_and_unknown_bytes_work() {
        let mut png = vec![0u8; 33];
        png[0..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");
        png[8..12].copy_from_slice(&13u32.to_be_bytes());
        png[12..16].copy_from_slice(b"IHDR");
        png[16..20].copy_from_slice(&1920u32.to_be_bytes());
        png[20..24].copy_from_slice(&1080u32.to_be_bytes());
        png[24] = 8;
        png[25] = 6; // RGBA
        let img = inspect(&png);
        assert_eq!(img.media_type, "image/png");
        assert!(img.summary.contains("1920 × 1080") && img.summary.contains("RGBA"), "{}", img.summary);

        let mut gz = vec![0x1F, 0x8B, 0x08, 0x08, 0, 0, 0, 0, 0, 3];
        gz.extend_from_slice(b"archive.tar\0");
        let gz_info = inspect(&gz);
        assert_eq!(gz_info.category, "compressed");
        assert!(gz_info.details.iter().any(|d| d.key == "originalName" && d.value == "archive.tar"));

        let raw = inspect(&[0x00, 0x01, 0x02, 0x03, 0xFF, 0xFE]);
        assert_eq!(raw.media_type, "application/octet-stream");
        assert!(raw.hex_preview.contains("00 01 02 03 ff fe"));
    }
}
