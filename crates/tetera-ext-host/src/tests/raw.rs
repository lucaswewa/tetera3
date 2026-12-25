//! ZIPs written by hand, byte by byte, nothing checked: the hostile packages that no ZIP
//! writer would write. Std only.
//!
//! The layout is PKWARE's APPNOTE: a local header and the data for each entry, then the
//! central directory, then its end record. No zip64: at most 65,535 entries, each under 4 GiB.

/// One entry, as it is to be written.
#[derive(Debug, Clone)]
pub struct Raw {
    /// Its name's bytes, in the central directory.
    pub name: Vec<u8>,
    /// Its name's bytes in its local header, if not the same.
    pub local_name: Option<Vec<u8>>,
    /// Its data as it is stored: deflated already, if `method` says so.
    pub data: Vec<u8>,
    /// 0, stored; 8, deflated; anything else, as it is.
    pub method: u16,
    /// The checksum it says.
    pub crc: u32,
    /// The size it says, unpacked.
    pub size: u32,
    /// Its Unix mode, made by Unix; 0 for none, made by MS-DOS.
    pub mode: u32,
    /// Its MS-DOS and Windows attributes, the external attributes' low half: `0x10` a folder,
    /// `0x400` a reparse point.
    pub attributes: u16,
    /// The general-purpose flags: bit 0, encrypted.
    pub flags: u16,
    /// The entry whose local header and data this one's central header points at, instead of
    /// its own: as a ZIP bomb's entries overlap.
    pub reuse: Option<usize>,
}

impl Raw {
    /// A file stored as it is, its checksum and size right, mode 644.
    pub fn stored(name: &str, data: &[u8]) -> Self {
        Self {
            name: name.as_bytes().to_vec(),
            local_name: None,
            data: data.to_vec(),
            method: 0,
            crc: crc32(data),
            size: u32::try_from(data.len()).expect("under 4 GiB"),
            mode: 0o100_644,
            attributes: 0,
            flags: 0,
            reuse: None,
        }
    }

    /// A file deflated in stored blocks (RFC 1951 §3.2.4): deflate that doesn't compress, its
    /// checksum and size right.
    pub fn deflated(name: &str, data: &[u8]) -> Self {
        let mut out = Vec::with_capacity(data.len() + data.len() / 65_535 * 5 + 5);
        let mut chunks = data.chunks(65_535).peekable();
        if chunks.peek().is_none() {
            out.extend_from_slice(&[1, 0, 0, 0xff, 0xff]);
        }
        while let Some(chunk) = chunks.next() {
            let last = chunks.peek().is_none();
            let len = u16::try_from(chunk.len()).expect("a block's length");
            out.push(u8::from(last));
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(&(!len).to_le_bytes());
            out.extend_from_slice(chunk);
        }
        Self {
            method: 8,
            data: out,
            ..Self::stored(name, data)
        }
    }

    /// A folder, as Info-ZIP writes one: its name ending in `/`, mode 755.
    pub fn folder(name: &str) -> Self {
        Self {
            mode: 0o040_755,
            attributes: 0x10,
            ..Self::stored(name, b"")
        }
    }

    /// The same, saying it unpacks to `size`.
    pub fn saying(mut self, size: u32) -> Self {
        self.size = size;
        self
    }

    /// The same, made by MS-DOS with these attributes, as Windows' own tools make entries.
    pub fn dos(mut self, attributes: u16) -> Self {
        self.mode = 0;
        self.attributes = attributes;
        self
    }
}

/// The ZIP of `entries`, in order.
pub fn zip(entries: &[Raw]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    let mut offsets = Vec::with_capacity(entries.len());
    for entry in entries {
        let compressed = u32::try_from(entry.data.len()).expect("under 4 GiB");
        let name_len = u16::try_from(entry.name.len()).expect("a short name");
        let offset = match entry.reuse {
            Some(other) => offsets[other],
            None => {
                let offset = u32::try_from(out.len()).expect("under 4 GiB");
                let local_name = entry.local_name.as_ref().unwrap_or(&entry.name);
                // The local header.
                put32(&mut out, 0x0403_4b50);
                put16(&mut out, 20);
                put16(&mut out, entry.flags);
                put16(&mut out, entry.method);
                put16(&mut out, 0);
                put16(&mut out, 0x21);
                put32(&mut out, entry.crc);
                put32(&mut out, compressed);
                put32(&mut out, entry.size);
                put16(
                    &mut out,
                    u16::try_from(local_name.len()).expect("a short name"),
                );
                put16(&mut out, 0);
                out.extend_from_slice(local_name);
                out.extend_from_slice(&entry.data);
                offset
            }
        };
        offsets.push(offset);
        // Its central header, made by Unix (3) when it has a mode, by MS-DOS (0) when not.
        put32(&mut central, 0x0201_4b50);
        put16(&mut central, if entry.mode == 0 { 20 } else { 3 << 8 | 20 });
        put16(&mut central, 20);
        put16(&mut central, entry.flags);
        put16(&mut central, entry.method);
        put16(&mut central, 0);
        put16(&mut central, 0x21);
        put32(&mut central, entry.crc);
        put32(&mut central, compressed);
        put32(&mut central, entry.size);
        put16(&mut central, name_len);
        put16(&mut central, 0);
        put16(&mut central, 0);
        put16(&mut central, 0);
        put16(&mut central, 0);
        put32(&mut central, entry.mode << 16 | u32::from(entry.attributes));
        put32(&mut central, offset);
        central.extend_from_slice(&entry.name);
    }
    let start = u32::try_from(out.len()).expect("under 4 GiB");
    let count = u16::try_from(entries.len()).expect("at most 65,535 entries");
    let size = u32::try_from(central.len()).expect("under 4 GiB");
    out.extend_from_slice(&central);
    put32(&mut out, 0x0605_4b50);
    put16(&mut out, 0);
    put16(&mut out, 0);
    put16(&mut out, count);
    put16(&mut out, count);
    put32(&mut out, size);
    put32(&mut out, start);
    put16(&mut out, 0);
    out
}

/// The CRC-32 of ZIP and PNG (ISO 3309), bit by bit.
pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0_u32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                crc >> 1 ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// Where a PE image's headers put the PE header, in these.
pub const PE_AT: usize = 0x80;

/// A PE image's headers, as Microsoft's "PE Format" lays them out: the MS-DOS header, its
/// `e_lfanew` at `0x3c` giving [`PE_AT`]; the PE header and the COFF header, with `machine`
/// and `characteristics`; and the optional header, PE32+'s size, beginning with `magic`.
pub fn pe(machine: u16, characteristics: u16, magic: u16) -> Vec<u8> {
    let mut head = vec![0_u8; PE_AT + 24 + 240];
    head[..2].copy_from_slice(b"MZ");
    head[0x3c..0x40].copy_from_slice(&(PE_AT as u32).to_le_bytes());
    head[PE_AT..PE_AT + 4].copy_from_slice(b"PE\0\0");
    head[PE_AT + 4..PE_AT + 6].copy_from_slice(&machine.to_le_bytes());
    head[PE_AT + 20..PE_AT + 22].copy_from_slice(&240_u16.to_le_bytes());
    head[PE_AT + 22..PE_AT + 24].copy_from_slice(&characteristics.to_le_bytes());
    head[PE_AT + 24..PE_AT + 26].copy_from_slice(&magic.to_le_bytes());
    head
}

/// The first 64 bytes of an ELF file: a Linux library's, for x86-64.
pub fn elf() -> Vec<u8> {
    let mut head = vec![0_u8; 64];
    head[..4].copy_from_slice(b"\x7fELF");
    head[4] = 2;
    head[5] = 1;
    head[6] = 1;
    head[16..18].copy_from_slice(&3_u16.to_le_bytes());
    head[18..20].copy_from_slice(&62_u16.to_le_bytes());
    head
}

fn put16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}
