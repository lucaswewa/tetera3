//! A Rust library's platform, from its headers (ADR-0028): a PE image, a DLL, for x86-64,
//! PE32+, as Tetera runs on Windows on x86-64 (ADR-0002). The headers are read as
//! Microsoft's "PE Format" lays them out:
//!
//! - the MS-DOS header, `MZ`, with the offset of the PE header at `0x3c`;
//! - the PE header, `PE\0\0`, then the COFF header: its `Machine` at 4 bytes in and its
//!   `Characteristics` at 22;
//! - the optional header, at 24 bytes in, its `Magic` first.

use crate::refusal::{Guard, Refusal};

/// How much of a library's start is read for its headers. Linkers put the PE header within
/// the first few hundred bytes.
pub(crate) const HEAD: usize = 4_096;

/// Where the MS-DOS header gives the PE header's offset.
const E_LFANEW: usize = 0x3c;

/// The COFF header's `Machine` for x86-64.
const AMD64: u16 = 0x8664;

/// The optional header's `Magic` for PE32+, a 64-bit image, and for PE32.
const PE32_PLUS: u16 = 0x20b;
const PE32: u16 = 0x10b;

/// The COFF header's `Characteristics`: an image that can run, and a DLL.
const EXECUTABLE_IMAGE: u16 = 0x0002;
const DLL: u16 = 0x2000;

/// Whether `head`, the first bytes of the library at `library` in its package, says a DLL for
/// x86-64. [`Guard::Platform`] saying what it is if not.
pub(crate) fn check(library: &str, head: &[u8]) -> Result<(), Refusal> {
    let refuse = |why: &str| {
        Err(Refusal::new(
            Guard::Platform,
            format!("the library `{library}` {why}: Tetera runs on Windows on x86-64"),
        ))
    };
    if head.starts_with(b"\x7fELF") {
        return refuse("is an ELF file, as Linux's libraries are, not a Windows DLL");
    }
    if head.len() < E_LFANEW + 4 || !head.starts_with(b"MZ") {
        return refuse("isn't a PE image: it doesn't begin with an MS-DOS header");
    }
    let at = u32::from_le_bytes(word(head, E_LFANEW)) as usize;
    let Some(end) = at.checked_add(26).filter(|&end| end <= head.len()) else {
        let why = if head.len() < HEAD {
            format!(
                "isn't a PE image: it ends before the PE header its MS-DOS header puts at byte {at}"
            )
        } else {
            format!(
                "isn't a PE image Tetera reads: its MS-DOS header puts its PE header at byte {at}, \
                 past its first {HEAD} bytes"
            )
        };
        return refuse(&why);
    };
    let header = &head[at..end];
    if !header.starts_with(b"PE\0\0") {
        return refuse("isn't a PE image: it has no PE header where its MS-DOS header says");
    }
    let machine = u16::from_le_bytes([header[4], header[5]]);
    if machine != AMD64 {
        return refuse(&format!("is built for {}", machine_name(machine)));
    }
    match u16::from_le_bytes([header[24], header[25]]) {
        PE32_PLUS => {}
        PE32 => return refuse("is a 32-bit image, PE32, not PE32+"),
        magic => {
            return refuse(&format!(
                "has no PE32+ optional header: its magic is 0x{magic:04x}"
            ));
        }
    }
    let characteristics = u16::from_le_bytes([header[22], header[23]]);
    if characteristics & DLL == 0 {
        if characteristics & EXECUTABLE_IMAGE != 0 {
            return refuse("isn't a DLL: it is a program");
        }
        return refuse("isn't a DLL");
    }
    Ok(())
}

/// The four bytes of `head` at `at`.
fn word(head: &[u8], at: usize) -> [u8; 4] {
    [head[at], head[at + 1], head[at + 2], head[at + 3]]
}

/// A COFF header's `Machine`, by name.
fn machine_name(machine: u16) -> String {
    match machine {
        0x014c => "x86".to_owned(),
        0x0200 => "Itanium".to_owned(),
        0x01c0 | 0x01c2 | 0x01c4 => "Arm".to_owned(),
        0xaa64 => "Arm64".to_owned(),
        0xa641 => "Arm64EC".to_owned(),
        0xa64e => "Arm64X".to_owned(),
        0x5032 | 0x5064 | 0x5128 => "RISC-V".to_owned(),
        0x6232 | 0x6264 => "LoongArch".to_owned(),
        other => format!("machine 0x{other:04x}"),
    }
}
