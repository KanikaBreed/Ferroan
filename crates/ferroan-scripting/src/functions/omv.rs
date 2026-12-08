/*
 * Copyright (c) 2006-2016, openmetaverse.co
 * Copyright (c) Contributors, http://opensimulator.org/
 * See CONTRIBUTORS.TXT for a full list of copyright holders.
 * All rights reserved.
 *
 * - Redistribution and use in source and binary forms, with or without
 *   modification, are permitted provided that the following conditions are met:
 *
 * - Redistributions of source code must retain the above copyright notice, this
 *   list of conditions and the following disclaimer.
 * - Neither the name of the openmetaverse.co nor the names
 *   of its contributors may be used to endorse or promote products derived from
 *   this software without specific prior written permission.
 *
 * THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
 * AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
 * IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
 * ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE
 * LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
 * CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
 * SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
 * INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
 * CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
 * ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
 * POSSIBILITY OF SUCH DAMAGE.
 */

// Ported to Rust for Ferroan from
//   OpenMetaverse.Types/Vector3.cs 917-996 (TryParse)
//   OpenMetaverse.Types/Quaternion.cs 84-92 (the three-component constructor),
//     1185-1290 (TryParse)
//   OpenMetaverse.Types/UUID.cs 846-1056 (TryParse), 1191 (ToString)
//   OpenMetaverse.Types/UtilsConversions.cs 2574-2597 (HexNibble),
//     2673 (HexToByte), 3722-3726 (charHighNibbleToHexChar),
//     3728-3850 (UUIDToDashString)
//   OpenSim-NGC/libopenmetaverse @ a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! The OpenMetaverse parsers `AutoCastString` reaches for (`LSLSystemAPI.cs`
//! 16604-16610): `Vector3.TryParse`, `Quaternion.TryParse` and
//! `UUID.TryParse`, with the guards, the mis-scans and the missing trailing
//! checks exactly as the pinned libopenmetaverse writes them. The vector and
//! rotation components parse through [`net::try_parse_float_component`]
//! (NumberStyles.Float under `Utils.EnUsCulture`); a UUID parses back to the
//! dashed lowercase text `UUID.ToString()` writes, which is what
//! `AutoCastString` stores.
//!
//! The walks index characters. C# indexes UTF-16 code units; every case the
//! recording carries is below the astral planes, and docs/found/Q362.md
//! records the difference.

use crate::functions::net;

/// `Vector3.TryParse` (Vector3.cs 922-996): the first ',' or '<' opens the
/// x component, the guards at 949 and 968 keep the slices inside the string,
/// and the z scan stops at a space or a '>'. There is no check that the text
/// ends with '>' — "<1, 2, 3" parses — and the comma guards make "1,2,3"
/// fail, both as written (docs/found/Q362.md).
pub fn vector3_try_parse(text: &str) -> Option<[f32; 3]> {
    let sp: Vec<char> = text.chars().collect();
    let len = sp.len();
    if len < 7 {
        return None;
    }
    let at = |range: std::ops::Range<usize>| -> String { sp[range].iter().collect() };

    // The first scan: the first ',' or '<', or the end with the last character.
    let mut comma = 0;
    let mut c;
    loop {
        c = sp[comma];
        if c == ',' || c == '<' {
            break;
        }
        comma += 1;
        if comma >= len {
            break;
        }
    }

    let mut start = 0;
    if c == '<' {
        comma += 1;
        start = comma;
        loop {
            comma += 1;
            if comma >= len || sp[comma] == ',' {
                break;
            }
        }
        if start > len - 6 {
            return None;
        }
    }
    let x = net::try_parse_float_component(&at(start..comma))?;

    comma += 1;
    start = comma;
    loop {
        comma += 1;
        if comma >= len || sp[comma] == ',' {
            break;
        }
    }
    if comma > len - 3 {
        return None;
    }
    let y = net::try_parse_float_component(&at(start..comma))?;

    comma += 1;
    start = comma;
    loop {
        comma += 1;
        if comma >= len {
            break;
        }
        c = sp[comma];
        if c == ' ' || c == '>' {
            break;
        }
    }
    let z = net::try_parse_float_component(&at(start..comma))?;
    Some([x, y, z])
}

/// `Quaternion.TryParse` (Quaternion.cs 1190-1290): the same walk with the
/// x guard at 1219 outside the '<' branch and a z guard at 1255. A z scan
/// that stops at '>' builds `Quaternion(x, y, z)`, whose W is the square root
/// of 1-x²-y²-z² above 1e-6 and 0 at or below it (Quaternion.cs 84-92); a z
/// scan that stops at ',' reads the fourth component.
///
/// The C# fourth-component slice throws `ArgumentOutOfRange` when the text
/// ends at a ',' (1273-1282); `AutoCastString`'s `EndsWith(">")` gate keeps
/// that input away from this parser, and the port refuses instead of throwing
/// (docs/found/Q362.md).
pub fn quaternion_try_parse(text: &str) -> Option<[f32; 4]> {
    let sp: Vec<char> = text.chars().collect();
    let len = sp.len();
    if len < 7 {
        return None;
    }
    let at = |range: std::ops::Range<usize>| -> String { sp[range].iter().collect() };

    let mut comma = 0;
    let mut c;
    loop {
        c = sp[comma];
        if c == ',' || c == '<' {
            break;
        }
        comma += 1;
        if comma >= len {
            break;
        }
    }

    let mut start = 0;
    if c == '<' {
        comma += 1;
        start = comma;
        loop {
            comma += 1;
            if comma >= len || sp[comma] == ',' {
                break;
            }
        }
    }
    if comma > len - 5 {
        return None;
    }
    let x = net::try_parse_float_component(&at(start..comma))?;

    comma += 1;
    start = comma;
    loop {
        comma += 1;
        if comma >= len || sp[comma] == ',' {
            break;
        }
    }
    if comma > len - 3 {
        return None;
    }
    let y = net::try_parse_float_component(&at(start..comma))?;

    comma += 1;
    start = comma;
    loop {
        comma += 1;
        if comma >= len {
            break;
        }
        c = sp[comma];
        if c == '>' || c == ',' {
            break;
        }
    }
    if comma >= len {
        return None;
    }
    let z = net::try_parse_float_component(&at(start..comma))?;

    if c == '>' {
        // Quaternion(x, y, z), Quaternion.cs 84-92.
        let xyzsum = 1.0 - x * x - y * y - z * z;
        let w = if xyzsum > 1e-6f32 { xyzsum.sqrt() } else { 0.0 };
        return Some([x, y, z, w]);
    }

    // c == ',': the fourth component.
    comma += 1;
    start = comma;
    loop {
        comma += 1;
        if comma >= len {
            break;
        }
        c = sp[comma];
        if c == ' ' || c == '>' {
            break;
        }
    }
    if comma > len {
        // The C# slice sp[start..comma] throws here (Quaternion.cs 1282);
        // AutoCastString's EndsWith(">") gate keeps this input out.
        return None;
    }
    let w = net::try_parse_float_component(&at(start..comma))?;
    Some([x, y, z, w])
}

/// `UUID.TryParse` (UUID.cs 846-1056) with the text `UUID.ToString()`
/// (1191, `UtilsConversions.UUIDToDashString` 3728) writes back: the dashed
/// lowercase 8-4-4-4-12 form, which is the input lowercased for a dashed
/// string and a dashed rewrite for the undashed 32-hex-digit form with up to
/// four trailing spaces. The hex check is `HexNibble` (2574-2597): '0'..'9',
/// 'a'..'f' and 'A'..'F' only; the C# `FormatException` the whole body
/// catches is the `None` here.
///
/// `AutoCastString` only calls this for a 36-character string, and
/// `llGetListEntryType` (LSLSystemAPI.cs 16119-16134) for any string element;
/// both read the same parse.
pub fn uuid_try_parse(text: &str) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut len = chars.len();
    if len < 32 {
        return None;
    }
    // The leading spaces skip, UUID.cs 865-871.
    let mut start = 0;
    while chars[start] == ' ' {
        start += 1;
        len -= 1;
        if len < 32 {
            return None;
        }
    }
    let val = &chars[start..start + len];
    let offsets: [usize; 16] = if val[8] == '-' {
        // The dashed form, UUID.cs 873-885: at least 36 characters, spaces
        // only past 35, the dashes at 8, 13, 18 and 23, then the hex pairs.
        if len < 36 {
            return None;
        }
        let mut l = len;
        while l > 36 {
            l -= 1;
            if val[l] != ' ' {
                return None;
            }
        }
        if val[13] != '-' || val[18] != '-' || val[23] != '-' {
            return None;
        }
        [0, 2, 4, 6, 9, 11, 14, 16, 19, 21, 24, 26, 28, 30, 32, 34]
    } else {
        // The undashed form, UUID.cs 1006-1012: spaces only past 31, then the
        // hex pairs of the first 32 characters.
        let mut l = len;
        while l > 32 {
            l -= 1;
            if val[l] != ' ' {
                return None;
            }
        }
        [0, 2, 4, 6, 8, 10, 12, 14, 16, 18, 20, 22, 24, 26, 28, 30]
    };
    let mut hex = String::with_capacity(32);
    for &off in &offsets {
        hex.push(hex_nibble(val[off])?);
        hex.push(hex_nibble(val[off + 1])?);
    }
    Some(format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    ))
}

/// `HexNibble(Char)` (UtilsConversions.cs 2574-2597) with the lowercase the
/// dash writer applies (3722-3726): the digit itself, or 'a'..'f'.
fn hex_nibble(c: char) -> Option<char> {
    match c {
        '0'..='9' | 'a'..='f' => Some(c),
        'A'..='F' => Some(char::from(b'a' + (c as u8 - b'A'))),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The recording's vector (case 8) plus the guards the port keeps: "1,2,3"
    /// is too short, "1,2345678" fails the y guard, "<1, 2, 3" parses without
    /// a '>'.
    #[test]
    fn the_vector_parse_answers() {
        assert_eq!(vector3_try_parse("<1, 2, 3>"), Some([1.0, 2.0, 3.0]));
        assert_eq!(
            vector3_try_parse("<1.5,-2.25,3e2>"),
            Some([1.5, -2.25, 300.0])
        );
        assert_eq!(vector3_try_parse("<1, 2, 3"), Some([1.0, 2.0, 3.0]));
        assert_eq!(vector3_try_parse("1,2,3"), None);
        assert_eq!(vector3_try_parse("1,2345678"), None);
        assert_eq!(vector3_try_parse("<1, 2>"), None);
        assert_eq!(vector3_try_parse("<a, 2, 3>"), None);
        assert_eq!(vector3_try_parse("1234567"), None);
        assert_eq!(
            vector3_try_parse("<1, 2, 3> trailing"),
            Some([1.0, 2.0, 3.0])
        );
    }

    /// The recording's rotation (cases 8 and 9) plus the three-component
    /// constructor: the z scan stopping at '>' builds Quaternion(x, y, z),
    /// whose W is sqrt(1-x²-y²-z²) above 1e-6 and 0 at or below.
    #[test]
    fn the_rotation_parse_answers() {
        assert_eq!(
            quaternion_try_parse("<1, 0, 0, 0>"),
            Some([1.0, 0.0, 0.0, 0.0])
        );
        // The z scan stops at the third comma, so the fourth component reads
        // the '>' and fails; the three-component W never comes into it.
        assert_eq!(quaternion_try_parse("<1,2,3,>"), None);
        assert_eq!(quaternion_try_parse("<0,0,0,>"), None);
        assert_eq!(quaternion_try_parse("<0.6,0.8,0,>"), None);
        // The z scan breaking at the '>' with xyzsum = 1 gives W = sqrt(1) = 1.
        assert_eq!(
            quaternion_try_parse("<0,0,0>1,2"),
            Some([0.0, 0.0, 0.0, 1.0])
        );
        // The z scan stops at the third comma, so the fourth component reads
        // the '>' and fails.
        assert_eq!(quaternion_try_parse("<0.5,0.5,0.5,>"), None);
        // The '<' opened a three-component rotation past a stray '>':
        // "<1,2,3>4,5>" has its commas at 2, 4 and 8, and the z scan breaks
        // at the '>' at 6.
        assert_eq!(
            quaternion_try_parse("<1,2,3>4,5>"),
            Some([1.0, 2.0, 3.0, 0.0])
        );
        // The four-component path never checks for a '>'.
        assert_eq!(
            quaternion_try_parse("<1, 2, 3, 4"),
            Some([1.0, 2.0, 3.0, 4.0])
        );
    }

    /// The recording's key (case 8): the dashed input parses and comes back
    /// lowercased; the zzzz string of case 11 does not parse.
    #[test]
    fn the_uuid_parse_answers() {
        assert_eq!(
            uuid_try_parse("11f8aa9c-b071-4242-836b-13b7abe0d489"),
            Some("11f8aa9c-b071-4242-836b-13b7abe0d489".to_string())
        );
        assert_eq!(
            uuid_try_parse("11F8AA9C-B071-4242-836B-13B7ABE0D489"),
            Some("11f8aa9c-b071-4242-836b-13b7abe0d489".to_string())
        );
        assert_eq!(
            uuid_try_parse("11f8aa9c-b071-4242-836b-13b7abe0d489  "),
            Some("11f8aa9c-b071-4242-836b-13b7abe0d489".to_string())
        );
        // The undashed 32-hex form rewrites with dashes.
        assert_eq!(
            uuid_try_parse("11f8aa9cb0714242836b13b7abe0d489"),
            Some("11f8aa9c-b071-4242-836b-13b7abe0d489".to_string())
        );
        assert_eq!(
            uuid_try_parse("11f8aa9cb0714242836b13b7abe0d489    "),
            Some("11f8aa9c-b071-4242-836b-13b7abe0d489".to_string())
        );
        assert_eq!(uuid_try_parse("zzzzzzzz-zzzz-zzzz-zzzz-zzzzzzzzzzzz"), None);
        assert_eq!(uuid_try_parse("11f8aa9c-b071-4242-836b-13b7abe0d48"), None);
        assert_eq!(
            uuid_try_parse("11f8aa9cb071-4242-836b-13b7abe0d489"),
            None,
            "the dash at 9 is not 8"
        );
        assert_eq!(uuid_try_parse("11f8aa9X-b071-4242-836b-13b7abe0d489"), None);
    }
}
