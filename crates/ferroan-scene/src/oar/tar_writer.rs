// Copyright (c) Contributors, http://opensimulator.org/
// See CONTRIBUTORS.TXT for a full list of copyright holders.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions are met:
//     * Redistributions of source code must retain the above copyright
//       notice, this list of conditions and the following disclaimer.
//     * Redistributions in binary form must reproduce the above copyright
//       notice, this list of conditions and the following disclaimer in the
//       documentation and/or other materials provided with the distribution.
//     * Neither the name of the OpenSimulator Project nor the
//       names of its contributors may be used to endorse or promote products
//       derived from this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE DEVELOPERS ``AS IS'' AND ANY
// EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED
// WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
// DISCLAIMED. IN NO EVENT SHALL THE CONTRIBUTORS BE LIABLE FOR ANY
// DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES
// (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES;
// LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND
// ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
// (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
// SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Framework.Serialization/TarArchiveWriter.cs
//     (WriteFile, Close, ConvertDecimalToPaddedOctalBytes, WriteEntry)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The tar v7 members `TarArchiveWriter` writes, byte for byte.
//!
//! A member is one 512-byte header and its body padded to a 512-byte multiple.
//! The header is not a `ustar` header: the magic stays zero, the mode, owner,
//! group and modification time are the three fixed strings the writer uses, and
//! the checksum field holds six octal digits, a NUL and the space the writer
//! leaves at 155. A path whose UTF-16 length is over 100 units gets a
//! `././@LongLink` member ahead of it, and every member's name field is the path
//! through the ASCII encoding, so a character past U+007F is one `?`. `close`
//! writes the two trailing zero blocks and flushes; the caller finishes the
//! stream it wrapped. `TarArchiveWriter.WriteDir` is not ported: nothing on the
//! save path writes a directory entry, and an unused method is a hard error in
//! this workspace. A path that ends in `/` still gets the directory type flag,
//! which is all `WriteDir` itself adds to `WriteFile`.
//!
//! `TarArchiveWriter` declares a size as an `int`, so a body over 2 GiB would
//! wrap into a negative octal field. The save layer refuses that body, and every
//! member count and path length, under `oar.save-members`,
//! `oar.save-member-bytes` and `oar.save-path-bytes` before a header exists.
//! Each of the three carries the figure this crate's own reader already uses, so
//! an archive Ferroan writes is one Ferroan reads back.

use std::io::{self, Write};

/// One tar block.
const BLOCK: usize = 512;
/// `WriteEntry`'s fixed mode, owner, group and modification-time fields.
const MODE: &[u8; 7] = b"0000777";
const OWNER: &[u8; 7] = b"0000764";
const GROUP: &[u8; 7] = b"0000764";
const MODIFIED: &[u8; 11] = b"11017037332";
/// The eight spaces `WriteEntry` lays over the checksum field before it sums.
const CHECKSUM_BLANK: &[u8; 8] = b"        ";
/// The name of the GNU long-name member `WriteFile` writes ahead of a long path.
const LONG_LINK: &[u8] = b"././@LongLink";
const TYPE_FILE: u8 = b'0';
const TYPE_DIRECTORY: u8 = b'5';
const TYPE_LONG_LINK: u8 = b'L';
/// The two zero blocks `Close` writes.
const TRAILER: [u8; BLOCK * 2] = [0; BLOCK * 2];
const ZEROES: [u8; BLOCK] = [0; BLOCK];

/// The message a body over the writer's `int` is refused with.
const BODY_TOO_LARGE: &str = "tar member body does not fit the writer's int size field";

/// Writes tar v7 members into one stream.
///
/// The stream is not closed or finished here: [`TarWriter::close`] writes the
/// trailer and flushes, and the caller closes what it wrapped.
#[derive(Debug)]
pub struct TarWriter<W: Write> {
    inner: W,
}

impl<W: Write> TarWriter<W> {
    /// Wrap `inner`. Nothing is written until a member or [`TarWriter::close`].
    pub fn new(inner: W) -> Self {
        Self { inner }
    }

    /// `WriteFile(path, data)`: the long-name member when the path is long, then
    /// the member itself.
    pub fn write_file(&mut self, path: &str, data: &[u8]) -> io::Result<()> {
        let size = size_field(data.len())?;
        let name = ascii_bytes(path);
        if path.encode_utf16().count() > 100 {
            let long_size = size_field(name.len())?;
            self.write_entry(LONG_LINK, &name, TYPE_LONG_LINK, long_size)?;
        }
        let kind = if path.ends_with('/') {
            TYPE_DIRECTORY
        } else {
            TYPE_FILE
        };
        self.write_entry(&name, data, kind, size)
    }

    /// `Close`: the two consecutive zero blocks, then a flush.
    pub fn close(&mut self) -> io::Result<()> {
        self.inner.write_all(&TRAILER)?;
        self.inner.flush()
    }

    /// `WriteEntry`: one header and its padded body.
    fn write_entry(&mut self, name: &[u8], data: &[u8], kind: u8, size: i32) -> io::Result<()> {
        let mut header = [0u8; BLOCK];
        let name_size = name.len().min(100);
        header[..name_size].copy_from_slice(&name[..name_size]);
        header[100..107].copy_from_slice(MODE);
        header[108..115].copy_from_slice(OWNER);
        header[116..123].copy_from_slice(GROUP);
        // `Array.Copy` of the octal field copies at most the field width. A
        // non-negative `int` needs at most 11 octal digits, so the field always
        // fits and byte 135 stays the NUL the header starts as.
        let digits = padded_octal(size, 11);
        header[124..135].copy_from_slice(&digits[..digits.len().min(11)]);
        header[136..147].copy_from_slice(MODIFIED);
        header[156] = kind;
        header[329..336].copy_from_slice(b"0000000");
        header[337..344].copy_from_slice(b"0000000");
        header[148..156].copy_from_slice(CHECKSUM_BLANK);
        let checksum: i32 = header.iter().map(|byte| *byte as i32).sum();
        let sum = padded_octal(checksum, 6);
        header[148..148 + sum.len().min(6)].copy_from_slice(&sum[..sum.len().min(6)]);
        // The writer sets only byte 154; the space at 155 stays, which is the
        // terminator the six digits leave behind.
        header[154] = 0;

        self.inner.write_all(&header)?;
        if !data.is_empty() {
            self.inner.write_all(data)?;
        }
        let remainder = data.len() % BLOCK;
        if remainder != 0 {
            // `512 - (data.Length % 512)` zero bytes, not the tail of the block.
            self.inner.write_all(&ZEROES[..BLOCK - remainder])?;
        }
        Ok(())
    }
}

/// The body length as the `int` the size field holds, or the refusal.
fn size_field(len: usize) -> io::Result<i32> {
    i32::try_from(len).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, BODY_TOO_LARGE))
}

/// `ConvertDecimalToPaddedOctalBytes`: the octal digits of `value`, least
/// significant last, left-padded with zeros to `padding`.
///
/// The C# builds each digit as `Convert.ToString((byte)'0' + d & 7)`, which is
/// `d & 7` because 48 is a multiple of 8, and shifts right by three. A value of
/// zero or less leaves the string empty, and the padding then fills it.
fn padded_octal(value: i32, padding: usize) -> Vec<u8> {
    let mut digits: Vec<u8> = Vec::new();
    let mut rest = value;
    while rest > 0 {
        digits.insert(0, b'0' + (rest & 7) as u8);
        rest >>= 3;
    }
    while digits.len() < padding {
        digits.insert(0, b'0');
    }
    digits
}

/// `Encoding.ASCII.GetBytes`: every character past U+007F becomes one `?`.
fn ascii_bytes(text: &str) -> Vec<u8> {
    text.chars()
        .map(|ch| if ch.is_ascii() { ch as u8 } else { b'?' })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The header `WriteEntry` builds for `name` and `size`, summed with its own
    /// checksum field as spaces.
    fn header(name: &[u8], size: i32, kind: u8) -> [u8; BLOCK] {
        let mut out = Vec::new();
        TarWriter::new(&mut out)
            .write_entry(name, &vec![0; size.max(0) as usize], kind, size)
            .unwrap();
        out[..BLOCK].try_into().unwrap()
    }

    #[test]
    fn padded_octal_matches_the_csharp_digit_loop() {
        assert_eq!(padded_octal(0, 11), b"00000000000");
        assert_eq!(padded_octal(339, 11), b"00000000523");
        // 130560 is 0o377000, the widest a 512-byte header can sum to.
        assert_eq!(padded_octal(130_560, 6), b"377000");
        assert_eq!(padded_octal(-1, 6), b"000000");
        // The widest non-negative `int` still fits the 11-digit size field, so
        // the truncation `Array.Copy` would do never runs on a size.
        assert_eq!(padded_octal(i32::MAX, 11), b"17777777777");
    }

    #[test]
    fn a_body_over_the_writers_int_is_refused_before_a_header_exists() {
        let error = size_field(i32::MAX as usize + 1).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        assert_eq!(error.to_string(), BODY_TOO_LARGE);
        assert!(size_field(i32::MAX as usize).is_ok());
        assert!(size_field(0).is_ok());
    }

    #[test]
    fn ascii_bytes_replaces_every_character_past_the_seven_bit() {
        assert_eq!(ascii_bytes("aé\u{4e2d}z"), b"a??z".to_vec());
        assert_eq!(ascii_bytes("plain.txt"), b"plain.txt".to_vec());
        assert_eq!(ascii_bytes("\u{7f}"), b"\x7f".to_vec());
    }

    #[test]
    fn a_header_carries_the_fixed_fields_and_the_sum_of_its_own_bytes() {
        let block = header(b"archive.xml", 11, TYPE_FILE);
        assert_eq!(&block[..11], b"archive.xml");
        assert!(block[11..100].iter().all(|byte| *byte == 0));
        assert_eq!(&block[100..108], b"0000777\0");
        assert_eq!(&block[108..116], b"0000764\0");
        assert_eq!(&block[116..124], b"0000764\0");
        assert_eq!(&block[124..135], b"00000000013");
        assert_eq!(block[135], 0);
        assert_eq!(&block[136..147], b"11017037332");
        assert_eq!(block[147], 0);
        assert_eq!(&block[148..154], b"010230");
        assert_eq!(block[154], 0);
        assert_eq!(block[155], b' ');
        assert_eq!(block[156], TYPE_FILE);
        assert!(block[157..257].iter().all(|byte| *byte == 0));
        // Not a ustar header: the magic and the version stay zero.
        assert_eq!(&block[257..265], &[0; 8]);
        assert_eq!(&block[265..271], &[0; 6]);
        assert_eq!(&block[329..336], b"0000000");
        assert_eq!(block[336], 0);
        assert_eq!(&block[337..344], b"0000000");
        assert!(block[344..].iter().all(|byte| *byte == 0));

        // The checksum is the sum of the header with its own field as spaces,
        // which is the value the pinned writer put in `single-first.oar`'s
        // header for a 339-byte `archive.xml`.
        let mut blanked = block;
        blanked[148..156].copy_from_slice(CHECKSUM_BLANK);
        let total: i32 = blanked.iter().map(|byte| *byte as i32).sum();
        assert_eq!(padded_octal(total, 6), b"010230");
        let fixture = header(b"archive.xml", 339, TYPE_FILE);
        assert_eq!(&fixture[148..154], b"010236");
    }

    #[test]
    fn a_long_path_writes_the_gnu_long_name_member_ahead_of_it() {
        let path = format!("notes/{}x.txt", "n".repeat(120));
        let mut out = Vec::new();
        TarWriter::new(&mut out).write_file(&path, b"long").unwrap();
        // The long-name member (header, then the whole path as its body), then
        // the member whose name field is cut at 100.
        assert_eq!(out.len(), 2 * (BLOCK + BLOCK));
        assert_eq!(&out[..13], LONG_LINK);
        assert_eq!(out[156], TYPE_LONG_LINK);
        // The path is 131 bytes, which is 0o203.
        assert_eq!(path.len(), 131);
        assert_eq!(&out[124..135], b"00000000203");
        assert_eq!(&out[BLOCK..BLOCK + 131], &ascii_bytes(&path));
        let cut = &out[2 * BLOCK..];
        assert_eq!(&cut[..100], &ascii_bytes(&path)[..100]);
        // A name that fills the field leaves no NUL, so the mode field follows
        // it directly.
        assert_eq!(&cut[100..107], b"0000777");
        assert_eq!(cut[156], TYPE_FILE);
        assert_eq!(&cut[124..135], b"00000000004");
    }

    #[test]
    fn a_path_of_exactly_100_units_gets_no_long_name_member() {
        let path = format!("{}{}", "a".repeat(96), ".txt");
        assert_eq!(path.chars().count(), 100);
        assert_eq!(path.encode_utf16().count(), 100);
        let mut out = Vec::new();
        TarWriter::new(&mut out).write_file(&path, b"x").unwrap();
        assert_eq!(out.len(), BLOCK + BLOCK);
        assert_eq!(&out[..100], path.as_bytes());
        assert_eq!(out[156], TYPE_FILE);

        // The count is UTF-16 units, so a character outside the BMP is two.
        let wide = "\u{1F600}".repeat(51);
        assert_eq!(wide.chars().count(), 51);
        assert_eq!(wide.encode_utf16().count(), 102);
        let mut out = Vec::new();
        TarWriter::new(&mut out).write_file(&wide, b"x").unwrap();
        assert_eq!(out.len(), 2 * (BLOCK + BLOCK));
        assert_eq!(&out[..13], LONG_LINK);
    }

    #[test]
    fn a_body_is_padded_to_a_block_and_an_exact_multiple_is_not() {
        let mut out = Vec::new();
        TarWriter::new(&mut out)
            .write_file("a.bin", &[7; 513])
            .unwrap();
        assert_eq!(out.len(), BLOCK + 2 * BLOCK);
        assert_eq!(&out[BLOCK..BLOCK + 513], &[7; 513]);
        assert!(
            out[BLOCK + 513..BLOCK + 2 * BLOCK]
                .iter()
                .all(|byte| *byte == 0)
        );

        let mut out = Vec::new();
        TarWriter::new(&mut out)
            .write_file("b.bin", &[7; 1024])
            .unwrap();
        assert_eq!(out.len(), BLOCK + 1024);
    }

    #[test]
    fn close_writes_two_zero_blocks_and_nothing_else() {
        let mut out = Vec::new();
        {
            let mut tar = TarWriter::new(&mut out);
            tar.write_file("a.txt", b"x").unwrap();
            tar.close().unwrap();
        }
        assert_eq!(out.len(), 2 * BLOCK + TRAILER.len());
        assert!(out[2 * BLOCK..].iter().all(|byte| *byte == 0));
    }
}
