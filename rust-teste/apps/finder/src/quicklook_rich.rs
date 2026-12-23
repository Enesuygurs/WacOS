//! Richer Quick Look preview formatters (pure Rust, zero new dependencies):
//! - Aligned RFC-4180 CSV/TSV tables
//! - Pretty-printed JSON (bounded 256 KB, falls back to raw if invalid)
//! - Clean Markdown reader view (headings, bullets, horizontal rules, fenced code)
//! - Read-only ZIP archive table of contents + size/compression ratio summary
//! - Binary magic-signature identification + bounded 4 KB hex dump

#![allow(dead_code)]

use std::fs::File;
use std::io::Read;
use std::path::Path;

use comum::tr_pick;

pub fn is_zip_ext(ext: &str) -> bool {
    ext.eq_ignore_ascii_case("zip")
}

pub fn is_rich_text_ext(ext: &str) -> bool {
    const EXTRA: &[&str] = &[
        "csv", "tsv", "json", "md", "markdown", "env", "lock", "diff", "patch",
        "vtt", "ass", "ps1xml", "dockerfile", "makefile", "toml", "yaml", "yml",
    ];
    EXTRA.iter().any(|e| ext.eq_ignore_ascii_case(e))
}

pub fn is_hex_preview_ext(ext: &str) -> bool {
    const BIN: &[&str] = &[
        "bin", "dat", "db", "sqlite", "sqlite3", "exe", "dll", "sys", "obj",
        "lib", "wasm", "7z", "rar", "tar", "gz", "xz", "iso", "lnk", "res",
    ];
    BIN.iter().any(|e| ext.eq_ignore_ascii_case(e))
}

pub fn parse_csv_row(line: &str, delim: char) -> Vec<String> {
    let mut cols = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '"' {
            if in_quotes && chars.peek() == Some(&'"') {
                cur.push('"');
                chars.next();
            } else {
                in_quotes = !in_quotes;
            }
        } else if c == delim && !in_quotes {
            cols.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
    }
    cols.push(cur);
    cols
}

pub fn format_csv_table(raw: &str, delim: char, max_rows: usize, max_cols: usize) -> Vec<String> {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut truncated = false;
    for line in raw.lines() {
        let trimmed = line.trim_end_matches('\r');
        if trimmed.is_empty() && rows.is_empty() {
            continue;
        }
        if rows.len() >= max_rows {
            truncated = true;
            break;
        }
        let mut r = parse_csv_row(trimmed, delim);
        if r.len() > max_cols {
            r.truncate(max_cols);
        }
        rows.push(r);
    }
    if rows.is_empty() {
        return Vec::new();
    }
    let ncols = rows.iter().map(|r| r.len()).max().unwrap_or(0).min(max_cols);
    let mut widths = vec![0usize; ncols];
    for r in &rows {
        for (c, cell) in r.iter().enumerate().take(ncols) {
            widths[c] = widths[c].max(cell.chars().count()).min(28);
        }
    }
    let mut out = Vec::with_capacity(rows.len() + 2);
    for (ri, r) in rows.iter().enumerate() {
        let mut line = String::new();
        for c in 0..ncols {
            if c > 0 {
                line.push_str(" │ ");
            }
            let raw_cell = r.get(c).map(String::as_str).unwrap_or("");
            let chars: Vec<char> = raw_cell.chars().collect();
            let cell = if chars.len() > widths[c] && widths[c] >= 2 {
                let mut t: String = chars[..widths[c] - 1].iter().collect();
                t.push('…');
                t
            } else {
                raw_cell.to_string()
            };
            let pad = widths[c].saturating_sub(cell.chars().count());
            line.push_str(&cell);
            for _ in 0..pad {
                line.push(' ');
            }
        }
        out.push(line);
        if ri == 0 && rows.len() > 1 {
            let mut sep = String::new();
            for (c, &w) in widths.iter().enumerate() {
                if c > 0 {
                    sep.push_str("─┼─");
                }
                for _ in 0..w.max(1) {
                    sep.push('─');
                }
            }
            out.push(sep);
        }
    }
    if truncated {
        out.push(format!("… ({})", tr_pick("{} linhas mostradas", "{} rows shown").replace("{}", &max_rows.to_string())));
    }
    out
}

pub fn format_json_pretty(raw: &str) -> Option<Vec<String>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 256 * 1024 {
        return None;
    }
    if !matches!(trimmed.as_bytes()[0], b'{' | b'[') {
        return None;
    }
    let mut out = String::with_capacity(trimmed.len() + trimmed.len() / 4);
    let mut indent: usize = 0;
    let mut in_str = false;
    let mut esc = false;
    let mut depth_stack: Vec<u8> = Vec::new();
    let mut expect_val = true;
    let push_indent = |s: &mut String, ind: usize| {
        for _ in 0..ind {
            s.push_str("  ");
        }
    };
    let bytes = trimmed.as_bytes();
    let mut chars = trimmed.char_indices().peekable();
    while let Some((idx, ch)) = chars.next() {
        if in_str {
            out.push(ch);
            if esc {
                esc = false;
            } else if ch == '\\' {
                esc = true;
            } else if ch == '"' {
                in_str = false;
            }
            continue;
        }
        if ch.is_whitespace() {
            continue;
        }
        match ch {
            '"' => {
                in_str = true;
                expect_val = false;
                out.push('"');
            }
            '{' | '[' => {
                let open = ch as u8;
                let close = if ch == '{' { b'}' } else { b']' };
                out.push(ch);
                // Peek non-whitespace to collapse empty {} / []
                let mut look = idx + ch.len_utf8();
                while look < bytes.len() && bytes[look].is_ascii_whitespace() {
                    look += 1;
                }
                if look < bytes.len() && bytes[look] == close {
                    depth_stack.push(open);
                    expect_val = false;
                } else {
                    depth_stack.push(open);
                    indent += 1;
                    out.push('\n');
                    push_indent(&mut out, indent);
                    expect_val = true;
                }
            }
            '}' | ']' => {
                let expected = if ch == '}' { b'{' } else { b'[' };
                if depth_stack.pop() != Some(expected) {
                    return None;
                }
                let prev_non_ws = out.as_bytes().last().copied();
                if prev_non_ws != Some(expected) {
                    indent = indent.saturating_sub(1);
                    out.push('\n');
                    push_indent(&mut out, indent);
                }
                out.push(ch);
                expect_val = false;
            }
            ',' => {
                if expect_val || depth_stack.is_empty() {
                    return None;
                }
                out.push(',');
                out.push('\n');
                push_indent(&mut out, indent);
                expect_val = true;
            }
            ':' => {
                out.push_str(": ");
                expect_val = true;
            }
            _ => {
                expect_val = false;
                out.push(ch);
            }
        }
    }
    if in_str || !depth_stack.is_empty() {
        return None;
    }
    Some(out.lines().take(20_000).map(|l| l.to_string()).collect())
}

pub fn format_markdown_reader(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut in_code = false;
    for raw_ln in raw.lines().take(20_000) {
        let ln = raw_ln.trim_end_matches('\r');
        let t = ln.trim_start();
        if t.starts_with("```") {
            in_code = !in_code;
            out.push(if in_code { "── code ──────────────────────────".into() } else { "──────────────────────────────────".into() });
            continue;
        }
        if in_code {
            out.push(format!("  {ln}"));
            continue;
        }
        if t == "---" || t == "***" || t == "___" {
            out.push("────────────────────────────────────────".into());
        } else if let Some(h) = t.strip_prefix("# ") {
            out.push(h.trim().to_uppercase());
            out.push("════════════════════════════════════════".into());
        } else if let Some(h) = t.strip_prefix("## ").or_else(|| t.strip_prefix("### ")) {
            out.push(format!("▸ {}", h.trim()));
        } else if let Some(b) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")) {
            let lead = ln.len().saturating_sub(t.len());
            out.push(format!("{}• {b}", " ".repeat(lead)));
        } else if let Some(q) = t.strip_prefix("> ") {
            out.push(format!("│ {q}"));
        } else {
            out.push(ln.replace('\t', "    "));
        }
    }
    out
}

pub fn format_zip_summary(path: &str, max_entries: usize) -> Vec<String> {
    let Ok(f) = File::open(path) else {
        return vec![tr_pick("Não foi possível abrir o arquivo ZIP.", "Unable to open ZIP archive.")];
    };
    let Ok(mut arc) = zip::ZipArchive::new(f) else {
        return vec![tr_pick("Arquivo ZIP inválido ou criptografado.", "Invalid or encrypted ZIP archive.")];
    };
    let total = arc.len();
    let mut entries: Vec<(String, u64, bool)> = Vec::new();
    let mut sum_uncomp: u64 = 0;
    let mut sum_comp: u64 = 0;
    let mut file_count: usize = 0;
    let mut dir_count: usize = 0;
    for i in 0..total {
        if let Ok(zf) = arc.by_index(i) {
            let is_d = zf.is_dir();
            if is_d {
                dir_count += 1;
            } else {
                file_count += 1;
                sum_uncomp = sum_uncomp.saturating_add(zf.size());
                sum_comp = sum_comp.saturating_add(zf.compressed_size());
            }
            if entries.len() < max_entries {
                entries.push((zf.name().to_string(), zf.size(), is_d));
            }
        }
    }
    let ratio = if sum_uncomp > 0 { 100.0 - (sum_comp as f64 * 100.0 / sum_uncomp as f64) } else { 0.0 };
    let name = Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut out = vec![
        format!("{}: {name}", tr_pick("Arquivo ZIP", "ZIP Archive")),
        tr_pick("Itens: {a} arquivos, {p} pastas", "Entries: {a} files, {p} folders").replace("{a}", &file_count.to_string()).replace("{p}", &dir_count.to_string()),
        tr_pick("Tamanho: {a} bytes -> {b} bytes ({p}% a menos)", "Size: {a} bytes -> {b} bytes ({p}% saved)")
            .replace("{a}", &sum_uncomp.to_string())
            .replace("{b}", &sum_comp.to_string())
            .replace("{p}", &format!("{:.1}", ratio.max(0.0))),
        "──────────────────────────────────────────────────".into(),
    ];
    for (n, sz, is_d) in entries {
        if is_d {
            out.push(format!("[{}]   {n}", tr_pick("pasta", "dir")));
        } else {
            out.push(format!("{sz:>9} B  {n}"));
        }
    }
    if total > max_entries {
        out.push(format!("… {}", tr_pick("e mais {} itens", "and {} more entries").replace("{}", &(total - max_entries).to_string())));
    }
    out
}

pub fn detect_magic(b: &[u8]) -> (&'static str, &'static str) {
    if b.starts_with(b"\x89PNG\r\n\x1a\n") { return ("Imagem PNG", "PNG image"); }
    if b.starts_with(&[0xFF, 0xD8, 0xFF]) { return ("Imagem JPEG", "JPEG image"); }
    if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") { return ("Imagem GIF", "GIF image"); }
    if b.starts_with(b"RIFF") && b.len() >= 12 && &b[8..12] == b"WEBP" { return ("Imagem WebP", "WebP image"); }
    if b.starts_with(b"%PDF-") { return ("Documento PDF", "PDF document"); }
    if b.starts_with(b"PK\x03\x04") || b.starts_with(b"PK\x05\x06") { return ("Arquivo ZIP", "ZIP archive"); }
    if b.starts_with(b"MZ") { return ("Executável PE do Windows / DLL", "Windows PE executable / DLL"); }
    if b.starts_with(b"\x7FELF") { return ("Binário ELF", "ELF binary"); }
    if b.starts_with(b"SQLite format 3\0") { return ("Banco de dados SQLite 3", "SQLite 3 database"); }
    if b.starts_with(b"7z\xBC\xAF\x27\x1C") { return ("Arquivo 7-Zip", "7-Zip archive"); }
    if b.starts_with(b"Rar!\x1A\x07") { return ("Arquivo RAR", "RAR archive"); }
    if b.starts_with(b"\x1F\x8B") { return ("Dados comprimidos GZIP", "GZIP compressed stream"); }
    if b.len() >= 8 && &b[4..8] == b"ftyp" { return ("Contêiner ISO BMFF / MP4", "ISO BMFF / MP4 container"); }
    ("Dados binários", "Binary data")
}

pub fn format_hex_lines(buf: &[u8], file_len: Option<u64>) -> Vec<String> {
    let mut out = Vec::new();
    let (pt, en) = detect_magic(buf);
    let kind = tr_pick(pt, en);
    let format = tr_pick("Formato", "Format");
    if let Some(sz) = file_len {
        out.push(format!("{format}: {kind} ({sz} {})", tr_pick("bytes", "bytes")));
    } else {
        out.push(format!("{format}: {kind}"));
    }
    out.push("Offset    00 01 02 03 04 05 06 07  08 09 0A 0B 0C 0D 0E 0F  ASCII".into());
    out.push("────────  ───────────────────────  ───────────────────────  ────────────────".into());
    for (row_idx, chunk) in buf.chunks(16).enumerate() {
        let mut hex = String::with_capacity(50);
        let mut ascii = String::with_capacity(16);
        for i in 0..16 {
            if i == 8 {
                hex.push(' ');
            }
            if let Some(&byte) = chunk.get(i) {
                hex.push_str(&format!("{byte:02X} "));
                ascii.push(if byte.is_ascii_graphic() || byte == b' ' { byte as char } else { '.' });
            } else {
                hex.push_str("   ");
                ascii.push(' ');
            }
        }
        out.push(format!("{:08X}  {hex} {ascii}", row_idx * 16));
    }
    out
}

pub fn format_hex_preview(path: &str, max_bytes: usize) -> Vec<String> {
    let Ok(mut f) = File::open(path) else {
        return vec![tr_pick("Não foi possível ler o arquivo.", "Unable to read file.")];
    };
    let len = f.metadata().ok().map(|m| m.len());
    let mut buf = vec![0u8; max_bytes];
    let n = f.read(&mut buf).unwrap_or(0);
    buf.truncate(n);
    format_hex_lines(&buf, len)
}

/// Dispatches rich preview formatting on a background Quick Look worker thread.
pub fn format_for_path(path: &str, raw_text: Option<&str>) -> Option<Vec<String>> {
    let ext = Path::new(path).extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    if is_zip_ext(&ext) {
        return Some(format_zip_summary(path, 200));
    }
    if is_hex_preview_ext(&ext) {
        return Some(format_hex_preview(path, 4096));
    }
    let text = raw_text?;
    match ext.as_str() {
        "csv" => Some(format_csv_table(text, ',', 250, 24)),
        "tsv" => Some(format_csv_table(text, '\t', 250, 24)),
        "json" => format_json_pretty(text),
        "md" | "markdown" => Some(format_markdown_reader(text)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn tmp_file(name: &str) -> std::path::PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let mut p = std::env::temp_dir();
        p.push(format!("wacos-qlrich-{}-{}-{name}", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed)));
        p
    }

    #[test]
    fn csv_and_tsv_tables_align_and_unquote() {
        let csv = "name,role,note\nAlice,Eng,\"hello, world\"\nBob,PM,\"quoted \"\"x\"\"\"\n";
        let lines = format_csv_table(csv, ',', 50, 10);
        assert!(lines.len() >= 4);
        assert!(lines[1].contains("┼"));
        assert!(lines[2].contains("hello, world"));
        assert!(lines[3].contains("quoted \"x\""));

        let tsv = format_csv_table("a\tb\n1\t2\n", '\t', 10, 10);
        assert_eq!(tsv.len(), 3);
    }

    #[test]
    fn json_pretty_formats_valid_and_rejects_malformed() {
        let pretty = format_json_pretty(r#"{"name":"WacOS","ver":71,"tags":["ui","fast"]}"#).unwrap();
        assert!(pretty.iter().any(|l| l.contains("\"ver\": 71")));
        assert!(format_json_pretty("{bad json").is_none());
        assert!(format_json_pretty("plain text").is_none());
    }

    #[test]
    fn markdown_reader_renders_headings_lists_and_code() {
        let md = "# Title\n- item one\n```rust\nlet x = 1;\n```\n";
        let out = format_markdown_reader(md);
        assert_eq!(out[0], "TITLE");
        assert!(out.iter().any(|l| l == "• item one"));
        assert!(out.iter().any(|l| l == "  let x = 1;"));
    }

    #[test]
    fn zip_summary_and_hex_dump_work_on_real_bytes() {
        let zp = tmp_file("test.zip");
        {
            let f = File::create(&zp).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            zw.start_file("hello.txt", zip::write::SimpleFileOptions::default()).unwrap();
            zw.write_all(b"Hello WacOS Quick Look!").unwrap();
            zw.finish().unwrap();
        }
        let zlines = format_zip_summary(&zp.to_string_lossy(), 20);
        assert!(zlines[0].contains("test.zip"));
        assert!(zlines.iter().any(|l| l.contains("hello.txt")));
        let _ = std::fs::remove_file(&zp);

        let hex = format_hex_lines(b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR", Some(16));
        assert!(hex[0].contains(&tr_pick("Imagem PNG", "PNG image")));
        assert!(hex[3].starts_with("00000000  89 50 4E 47"));
    }
}
