//! `avce-from-object` — translate a relocatable object into the `AVCE`
//! container `avm-pkg build` accepts (U26).
//!
//! ```text
//! avce-from-object <object.o> [-o <out.avce>]
//! ```
//!
//! The default output is the input path with its extension replaced by
//! `.avce`. A successful run prints one line naming the arch, function,
//! import and relocation counts plus the output path, so a script can check
//! what it converted rather than only that the command exited 0.
//!
//! Exit: 0 converted, 1 refused (the reason is on stderr), 2 usage.
//!
//! This is the step between a compiler that emits a relocatable object
//! (`rustc --emit=obj`) and the cell pipeline (`avm-pkg build`,
//! `avm-pkg load`, `cps_worker --image`). It reads and rewrites bytes only;
//! nothing is executed and no symbol is resolved — imports are recorded for
//! the cell's Cedar `Call:<symbol>` gate.

use avm_exec::convert_object;
use std::path::PathBuf;

fn usage() -> ! {
    eprintln!("usage: avce-from-object <object.o> [-o <out.avce>]");
    std::process::exit(2)
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mut input: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-o" | "--output" => match args.next() {
                Some(path) => output = Some(PathBuf::from(path)),
                None => usage(),
            },
            "-h" | "--help" => usage(),
            other if other.starts_with('-') => {
                eprintln!("avce-from-object: unknown flag {other:?}");
                usage()
            }
            path => {
                if input.is_some() {
                    eprintln!("avce-from-object: one object at a time");
                    usage()
                }
                input = Some(PathBuf::from(path));
            }
        }
    }
    let input = input.unwrap_or_else(|| usage());
    let output = output.unwrap_or_else(|| input.with_extension("avce"));

    let bytes = match std::fs::read(&input) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("avce-from-object: cannot read {}: {error}", input.display());
            std::process::exit(1);
        }
    };
    let doc = match convert_object(&bytes) {
        Ok(doc) => doc,
        Err(error) => {
            eprintln!("avce-from-object: {}: {error}", input.display());
            std::process::exit(1);
        }
    };

    let output_bytes = match encode(&doc) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("avce-from-object: {error}");
            std::process::exit(1);
        }
    };
    if let Err(error) = std::fs::write(&output, &output_bytes) {
        eprintln!(
            "avce-from-object: cannot write {}: {error}",
            output.display()
        );
        std::process::exit(1);
    }

    let relocations: usize = doc.functions.iter().map(|f| f.relocs.len()).sum::<usize>()
        + doc.data.iter().map(|d| d.relocs.len()).sum::<usize>();
    println!(
        "ok {}: arch={} functions={} data={} imports={} relocations={} -> {}",
        input.display(),
        doc.arch,
        doc.functions.len(),
        doc.data.len(),
        doc.imports.len(),
        relocations,
        output.display()
    );
}

/// Encode the parsed document as the `AVCE` wire format `parse_avce` reads.
/// Version 3 adds the data list between the functions and the imports, with
/// each data symbol's own relocations (a pointer table); version 2 carried
/// data as bare bytes, and version 1 has no data. (`avm-exec` has a reader for
/// it, and `avm-pkg build` takes the bytes; this is the writer half the
/// pipeline was missing.)
fn encode(doc: &avm_exec::AvceDoc) -> Result<Vec<u8>, String> {
    if doc.functions.is_empty() {
        return Err("refusing to write a container with no functions".into());
    }
    for d in &doc.data {
        if d.bytes.is_empty() {
            return Err(format!(
                "refusing to write an empty data symbol {:?}",
                d.name
            ));
        }
    }
    let mut b = Vec::new();
    b.extend_from_slice(&0x4156_4345u32.to_le_bytes());
    b.extend_from_slice(&3u16.to_le_bytes());
    put_str(&mut b, &doc.arch);
    b.extend_from_slice(&(doc.functions.len() as u32).to_le_bytes());
    for f in &doc.functions {
        put_str(&mut b, &f.name);
        b.extend_from_slice(&(f.body.len() as u32).to_le_bytes());
        b.extend_from_slice(&f.body);
        b.extend_from_slice(&(f.relocs.len() as u32).to_le_bytes());
        for r in &f.relocs {
            b.extend_from_slice(&r.offset.to_le_bytes());
            b.extend_from_slice(&r.addend.to_le_bytes());
            put_str(&mut b, &r.kind);
            put_str(&mut b, &r.symbol);
        }
    }
    b.extend_from_slice(&(doc.data.len() as u32).to_le_bytes());
    for d in &doc.data {
        put_str(&mut b, &d.name);
        b.extend_from_slice(&(d.bytes.len() as u32).to_le_bytes());
        b.extend_from_slice(&d.bytes);
        b.extend_from_slice(&(d.relocs.len() as u32).to_le_bytes());
        for r in &d.relocs {
            b.extend_from_slice(&r.offset.to_le_bytes());
            b.extend_from_slice(&r.addend.to_le_bytes());
            put_str(&mut b, &r.kind);
            put_str(&mut b, &r.symbol);
        }
    }
    b.extend_from_slice(&(doc.imports.len() as u32).to_le_bytes());
    for name in &doc.imports {
        put_str(&mut b, name);
    }
    Ok(b)
}

fn put_str(b: &mut Vec<u8>, s: &str) {
    b.extend_from_slice(&(s.len() as u32).to_le_bytes());
    b.extend_from_slice(s.as_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;
    use avm_exec::{parse_avce, AvceDoc, AvceFn, AvceReloc};
    use std::path::Path;

    #[test]
    fn encode_round_trips_through_the_reader_build_uses() {
        let doc = AvceDoc {
            arch: "aarch64".into(),
            data: vec![],
            functions: vec![AvceFn {
                name: "main".into(),
                body: vec![0xD5, 0x03, 0x24, 0x5F, 0xC0, 0x03, 0x5F, 0xD6],
                relocs: vec![AvceReloc {
                    offset: 0,
                    addend: 0,
                    kind: "Arm64Call".into(),
                    symbol: "au_cap_read".into(),
                }],
            }],
            imports: vec!["au_cap_read".into()],
        };
        let bytes = encode(&doc).unwrap();
        assert_eq!(parse_avce(&bytes).unwrap(), doc);
    }

    #[test]
    fn an_empty_container_is_refused() {
        let doc = AvceDoc {
            arch: "aarch64".into(),
            data: vec![],
            functions: vec![],
            imports: vec![],
        };
        assert!(encode(&doc).is_err());
    }

    /// The data list survives the writer/reader pair the build path uses:
    /// this is the exact container `avm-pkg build` parses into a cell.
    #[test]
    fn a_data_symbol_round_trips_through_the_container() {
        let doc = AvceDoc {
            arch: "aarch64".into(),
            functions: vec![AvceFn {
                name: "main".into(),
                body: vec![0x08, 0x00, 0x00, 0x90, 0xC0, 0x03, 0x5F, 0xD6],
                relocs: vec![AvceReloc {
                    offset: 0,
                    addend: 0,
                    kind: "Arm64AdrPrelPgHi21".into(),
                    symbol: ".rodata".into(),
                }],
            }],
            data: vec![avm_exec::AvceData {
                name: ".rodata".into(),
                bytes: b"hello cell".to_vec(),
                relocs: vec![AvceReloc {
                    offset: 0,
                    addend: 0,
                    kind: "Arm64Prel32".into(),
                    symbol: "main".into(),
                }],
            }],
            imports: vec![],
        };
        let bytes = encode(&doc).unwrap();
        assert_eq!(
            u16::from_le_bytes(bytes[4..6].try_into().unwrap()),
            3,
            "a container that carries data relocations is version 3"
        );
        assert_eq!(parse_avce(&bytes).unwrap(), doc);
    }

    #[test]
    fn the_default_output_replaces_the_extension() {
        let input = Path::new("/tmp/cell.o");
        assert_eq!(input.with_extension("avce"), Path::new("/tmp/cell.avce"));
    }
}
