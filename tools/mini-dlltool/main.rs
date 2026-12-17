//! A tiny stand-in for binutils' `dlltool`, only covering how rustc calls it.
//!
//! The `x86_64-pc-windows-gnu` toolchain ships `dlltool.exe` but not the
//! assembler (`as.exe`) that it shells out to, so any crate that uses
//! `raw-dylib` fails to build unless a full MinGW is installed. This program
//! writes the same import library objects directly, without an assembler.
//!
//! Usage (as rustc does it): dlltool -d x.def -D x.dll -l out.lib -m i386:x86-64
//!                           -f --64 --no-leading-underscore --temp-prefix x.dll

use std::{env, fs, process::exit};

const REL_ADDR32NB: u16 = 3; // image-relative 32-bit address
const REL_REL32: u16 = 4; // rip-relative 32-bit address

const SCN_TEXT: u32 = 0x6000_0020 | 0x0030_0000; // code, rx, align 4
const SCN_DATA8: u32 = 0xC000_0040 | 0x0040_0000; // data, rw, align 8
const SCN_DATA4: u32 = 0xC000_0040 | 0x0030_0000; // data, rw, align 4
const SCN_DATA2: u32 = 0xC000_0040 | 0x0020_0000; // data, rw, align 2

struct Reloc {
    offset: u32,
    symbol: usize,
    kind: u16,
}

struct Section {
    name: &'static str,
    flags: u32,
    data: Vec<u8>,
    relocs: Vec<Reloc>,
}

struct Symbol {
    name: String,
    section: i16, // 1-based, 0 = undefined
    external: bool,
}

fn section(name: &'static str, flags: u32, data: Vec<u8>, relocs: Vec<Reloc>) -> Section {
    Section { name, flags, data, relocs }
}

fn rva(offset: u32, symbol: usize) -> Reloc {
    Reloc { offset, symbol, kind: REL_ADDR32NB }
}

fn write_object(sections: &[Section], symbols: &[Symbol]) -> Vec<u8> {
    let mut out = Vec::new();
    let header_size = 20 + 40 * sections.len();

    let mut cursor = header_size;
    let mut layout = Vec::new();
    for s in sections {
        let data_at = cursor;
        cursor += s.data.len();
        let reloc_at = cursor;
        cursor += s.relocs.len() * 10;
        layout.push((data_at, reloc_at));
    }

    out.extend(0x8664u16.to_le_bytes());
    out.extend((sections.len() as u16).to_le_bytes());
    out.extend(0u32.to_le_bytes());
    out.extend((cursor as u32).to_le_bytes());
    out.extend((symbols.len() as u32).to_le_bytes());
    out.extend(0u16.to_le_bytes());
    out.extend(0u16.to_le_bytes());

    for (s, (data_at, reloc_at)) in sections.iter().zip(&layout) {
        let mut name = [0u8; 8];
        name[..s.name.len()].copy_from_slice(s.name.as_bytes());
        out.extend(name);
        out.extend(0u32.to_le_bytes());
        out.extend(0u32.to_le_bytes());
        out.extend((s.data.len() as u32).to_le_bytes());
        out.extend((*data_at as u32).to_le_bytes());
        out.extend(if s.relocs.is_empty() { 0u32 } else { *reloc_at as u32 }.to_le_bytes());
        out.extend(0u32.to_le_bytes());
        out.extend((s.relocs.len() as u16).to_le_bytes());
        out.extend(0u16.to_le_bytes());
        out.extend(s.flags.to_le_bytes());
    }

    for s in sections {
        out.extend(&s.data);
        for r in &s.relocs {
            out.extend(r.offset.to_le_bytes());
            out.extend((r.symbol as u32).to_le_bytes());
            out.extend(r.kind.to_le_bytes());
        }
    }

    let mut strings: Vec<u8> = Vec::new();
    for s in symbols {
        if s.name.len() <= 8 {
            let mut name = [0u8; 8];
            name[..s.name.len()].copy_from_slice(s.name.as_bytes());
            out.extend(name);
        } else {
            out.extend(0u32.to_le_bytes());
            out.extend((strings.len() as u32 + 4).to_le_bytes());
            strings.extend(s.name.as_bytes());
            strings.push(0);
        }
        out.extend(0u32.to_le_bytes()); // value
        out.extend(s.section.to_le_bytes());
        out.extend(0u16.to_le_bytes()); // type
        out.push(if s.external { 2 } else { 3 });
        out.push(0);
    }
    out.extend((strings.len() as u32 + 4).to_le_bytes());
    out.extend(strings);
    out
}

fn external(name: impl Into<String>, section: i16) -> Symbol {
    Symbol { name: name.into(), section, external: true }
}

fn local(name: impl Into<String>, section: i16) -> Symbol {
    Symbol { name: name.into(), section, external: false }
}

/// The import directory entry, plus the start of both thunk tables.
fn head_object(head: &str, iname: &str) -> Vec<u8> {
    let sections = [
        section(".idata$2", SCN_DATA4, vec![0; 20], vec![rva(0, 0), rva(12, 3), rva(16, 1)]),
        section(".idata$5", SCN_DATA8, vec![], vec![]),
        section(".idata$4", SCN_DATA8, vec![], vec![]),
    ];
    let symbols = [
        local("hname", 3),
        local("fthunk", 2),
        external(head, 1),
        external(iname, 0),
    ];
    write_object(&sections, &symbols)
}

/// Null terminators for the thunk tables, plus the name of the DLL.
fn tail_object(iname: &str, dll: &str) -> Vec<u8> {
    let mut name = dll.as_bytes().to_vec();
    name.push(0);
    if name.len() % 2 == 1 {
        name.push(0);
    }
    let sections = [
        section(".idata$4", SCN_DATA8, vec![0; 8], vec![]),
        section(".idata$5", SCN_DATA8, vec![0; 8], vec![]),
        section(".idata$7", SCN_DATA4, name, vec![]),
    ];
    write_object(&sections, &[external(iname, 3)])
}

struct Export {
    name: String,
    ordinal: Option<u16>,
    data: bool,
}

fn import_object(export: &Export, head: &str) -> Vec<u8> {
    // symbols: 0 = hint/name section, 1 = __imp_x, 2 = head, 3 = x
    let mut sections = vec![section(
        ".text",
        SCN_TEXT,
        vec![0xFF, 0x25, 0, 0, 0, 0, 0x90, 0x90],
        vec![Reloc { offset: 2, symbol: 1, kind: REL_REL32 }],
    )];
    // keeps the directory entry alive whenever any import is used
    sections.push(section(".idata$7", SCN_DATA4, vec![0; 4], vec![rva(0, 2)]));

    match export.ordinal {
        Some(ordinal) => {
            let thunk = ((1u64 << 63) | ordinal as u64).to_le_bytes().to_vec();
            sections.push(section(".idata$5", SCN_DATA8, thunk.clone(), vec![]));
            sections.push(section(".idata$4", SCN_DATA8, thunk, vec![]));
            sections.push(section(".idata$6", SCN_DATA2, vec![], vec![]));
        }
        None => {
            let mut hint_name = vec![0u8, 0];
            hint_name.extend(export.name.as_bytes());
            hint_name.push(0);
            if hint_name.len() % 2 == 1 {
                hint_name.push(0);
            }
            sections.push(section(".idata$5", SCN_DATA8, vec![0; 8], vec![rva(0, 0)]));
            sections.push(section(".idata$4", SCN_DATA8, vec![0; 8], vec![rva(0, 0)]));
            sections.push(section(".idata$6", SCN_DATA2, hint_name, vec![]));
        }
    }

    let mut symbols = vec![
        local("hintname", 5),
        external(format!("__imp_{}", export.name), 3),
        external(head, 0),
    ];
    if !export.data {
        symbols.push(external(export.name.clone(), 1));
    }
    write_object(&sections, &symbols)
}

struct Member {
    name: String,
    data: Vec<u8>,
    defines: Vec<String>,
}

fn write_archive(members: &[Member]) -> Vec<u8> {
    fn entry_header(name: &str, size: usize) -> Vec<u8> {
        format!("{name:<16}{:<12}{:<6}{:<6}{:<8}{size:<10}`\n", 0, 0, 0, "100644").into_bytes()
    }

    let mut long_names = Vec::new();
    let mut headers = Vec::new();
    for m in members {
        let short = format!("{}/", m.name);
        if short.len() <= 16 {
            headers.push(short);
        } else {
            headers.push(format!("/{}", long_names.len()));
            long_names.extend(short.as_bytes());
            long_names.push(b'\n');
        }
    }
    if long_names.len() % 2 == 1 {
        long_names.push(b'\n');
    }

    let count: usize = members.iter().map(|m| m.defines.len()).sum();
    let names: usize = members.iter().flat_map(|m| &m.defines).map(|d| d.len() + 1).sum();
    let index_size = 4 + 4 * count + names;
    let index_padded = index_size + index_size % 2;

    let mut offset = 8 + 60 + index_padded;
    if !long_names.is_empty() {
        offset += 60 + long_names.len();
    }
    let mut offsets = Vec::new();
    for m in members {
        offsets.push(offset);
        offset += 60 + m.data.len() + m.data.len() % 2;
    }

    let mut out = b"!<arch>\n".to_vec();
    out.extend(entry_header("/", index_padded));
    out.extend((count as u32).to_be_bytes());
    for (m, at) in members.iter().zip(&offsets) {
        for _ in &m.defines {
            out.extend((*at as u32).to_be_bytes());
        }
    }
    for d in members.iter().flat_map(|m| &m.defines) {
        out.extend(d.as_bytes());
        out.push(0);
    }
    if index_size % 2 == 1 {
        out.push(0);
    }
    if !long_names.is_empty() {
        out.extend(entry_header("//", long_names.len()));
        out.extend(&long_names);
    }
    for (m, header) in members.iter().zip(&headers) {
        out.extend(entry_header(header, m.data.len()));
        out.extend(&m.data);
        if m.data.len() % 2 == 1 {
            out.push(b'\n');
        }
    }
    out
}

fn parse_def(text: &str) -> Vec<Export> {
    let mut exports = Vec::new();
    let mut in_exports = false;
    for line in text.lines() {
        let line = line.split(';').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line.eq_ignore_ascii_case("EXPORTS") {
            in_exports = true;
            continue;
        }
        if !in_exports {
            continue;
        }
        let mut parts = line.split_whitespace();
        let name = parts.next().unwrap().trim_matches('"').to_string();
        let mut export = Export { name, ordinal: None, data: false };
        for part in parts {
            if let Some(ordinal) = part.strip_prefix('@') {
                export.ordinal = ordinal.parse().ok();
            } else if part.eq_ignore_ascii_case("DATA") {
                export.data = true;
            }
        }
        exports.push(export);
    }
    exports
}

fn main() {
    let mut args = env::args().skip(1);
    let (mut def, mut dll, mut lib, mut prefix) = (None, None, None, None);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-d" => def = args.next(),
            "-D" => dll = args.next(),
            "-l" => lib = args.next(),
            "--temp-prefix" => prefix = args.next(),
            "-m" => {
                let machine = args.next().unwrap_or_default();
                if machine != "i386:x86-64" {
                    eprintln!("mini-dlltool: unsupported machine '{machine}'");
                    exit(1);
                }
            }
            _ => {}
        }
    }
    let (Some(def), Some(dll), Some(lib)) = (def, dll, lib) else {
        eprintln!("mini-dlltool: -d, -D and -l are all required");
        exit(1);
    };
    let prefix = prefix.unwrap_or_else(|| dll.clone());

    let text = fs::read_to_string(&def).unwrap_or_else(|e| {
        eprintln!("mini-dlltool: cannot read {def}: {e}");
        exit(1);
    });

    // must be unique for each import library, as one program links many of them
    let id: String = lib.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    let head = format!("_head_{id}");
    let iname = format!("{id}_iname");

    // the linker orders these by name, so it has to be h < s < t
    let mut members = vec![Member {
        name: format!("{prefix}h.o"),
        data: head_object(&head, &iname),
        defines: vec![head.clone()],
    }];
    for (i, export) in parse_def(&text).iter().enumerate() {
        let mut defines = vec![format!("__imp_{}", export.name)];
        if !export.data {
            defines.push(export.name.clone());
        }
        members.push(Member {
            name: format!("{prefix}s{i:05}.o"),
            data: import_object(export, &head),
            defines,
        });
    }
    members.push(Member {
        name: format!("{prefix}t.o"),
        data: tail_object(&iname, &dll),
        defines: vec![iname.clone()],
    });

    if let Err(e) = fs::write(&lib, write_archive(&members)) {
        eprintln!("mini-dlltool: cannot write {lib}: {e}");
        exit(1);
    }
}
