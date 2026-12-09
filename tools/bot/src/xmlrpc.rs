// Copyright (c) 2006-2016, openmetaverse.co
// All rights reserved.
//
// - Redistribution and use in source and binary forms, with or without
//   modification, are permitted provided that the following conditions are met:
//
// - Redistributions of source code must retain the above copyright notice, this
//   list of conditions and the following disclaimer.
// - Neither the name of the openmetaverse.co nor the names
//   of its contributors may be used to endorse or promote products derived from
//   this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
// AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
// ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE
// LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
// CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
// SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
// INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
// CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
// ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
// POSSIBILITY OF SUCH DAMAGE.
//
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
// Written for Ferroan from the XML-RPC specification (xmlrpc.com) and the
// C# sources
//   OpenMetaverse/Login.cs (the login_to_simulator call: one struct param)
//   OpenSim-NGC/libopenmetaverse @ a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b
//   Source/OpenSim.Framework.Servers.HttpServer/BaseHttpServer.cs
//     (XmlRpcRequestDeserializer on the request, XmlRpcResponseSerializer
//     with an unformatted UTF-8 writer on the reply)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Tranquillity's XML-RPC library ships only as Library/xmlrpc.dll. The
// shapes here are checked against that assembly's output by
// tools/login-oracle (fixtures/login).
// This file is a clean rewrite for the MIT relicense (Q408) and contains no
// Aurora Viewer code.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! XML-RPC values as LLSD, for `login_to_simulator`.
//!
//! A call carries one value per `<param>`; the login call has one, a struct.
//! A reply carries one `<param>` or a `<fault>`; a parameter that is only
//! `faultCode` and `faultString` is how Tranquillity sends a fault. Values map onto LLSD:
//! `struct` is a map, `array` an array, `i4`/`int` an integer, `boolean`,
//! `double`, `base64` binary, and `string` (or bare text) a string.
//! `dateTime.iso8601` stays the text it was sent as.

use base64::Engine as _;
use ferroan_llsd::xml::{self, Element};
use ferroan_llsd::{Llsd, Map};

/// A `methodCall` with one parameter.
pub fn build_call(method: &str, param: &Llsd) -> String {
    let mut out = String::from("<?xml version=\"1.0\"?><methodCall><methodName>");
    xml::escape(method, &mut out);
    out.push_str("</methodName><params><param>");
    write_value(param, &mut out);
    out.push_str("</param></params></methodCall>");
    out
}

/// One `<value>` element for `value`.
fn write_value(value: &Llsd, out: &mut String) {
    out.push_str("<value>");
    match value {
        Llsd::Undef => out.push_str("<string></string>"),
        Llsd::Boolean(flag) => {
            out.push_str(if *flag {
                "<boolean>1</boolean>"
            } else {
                "<boolean>0</boolean>"
            });
        }
        Llsd::Integer(number) => {
            out.push_str("<i4>");
            out.push_str(&number.to_string());
            out.push_str("</i4>");
        }
        Llsd::Real(number) => {
            out.push_str("<double>");
            out.push_str(&number.to_string());
            out.push_str("</double>");
        }
        Llsd::Binary(bytes) => {
            out.push_str("<base64>");
            out.push_str(&base64::engine::general_purpose::STANDARD.encode(bytes));
            out.push_str("</base64>");
        }
        Llsd::Array(items) => {
            out.push_str("<array><data>");
            for item in items {
                write_value(item, out);
            }
            out.push_str("</data></array>");
        }
        Llsd::Map(members) => {
            out.push_str("<struct>");
            for (name, member) in members {
                out.push_str("<member><name>");
                xml::escape(name, out);
                out.push_str("</name>");
                write_value(member, out);
                out.push_str("</member>");
            }
            out.push_str("</struct>");
        }
        other => {
            // Strings, UUIDs, URIs and dates travel as text.
            out.push_str("<string>");
            xml::escape(&other.to_string_value(), out);
            out.push_str("</string>");
        }
    }
    out.push_str("</value>");
}

#[derive(Debug, thiserror::Error)]
pub enum XmlRpcError {
    #[error("xml parse error: {0}")]
    Xml(#[from] xml::XmlError),
    #[error("fault {code}: {message}")]
    Fault { code: i32, message: String },
    #[error("malformed response")]
    Malformed,
}

/// The first parameter of a `methodResponse`.
pub fn parse_response(body: &[u8]) -> Result<Llsd, XmlRpcError> {
    let root = xml::parse_document(body)?;
    if root.name != "methodResponse" {
        return Err(XmlRpcError::Malformed);
    }
    if let Some(fault) = root.child("fault") {
        let detail = parse_value(fault.child("value").ok_or(XmlRpcError::Malformed)?)?;
        return Err(XmlRpcError::Fault {
            code: detail.get("faultCode").as_i32(),
            message: detail.get("faultString").to_string_value(),
        });
    }
    let value = root
        .child("params")
        .and_then(|params| params.child("param"))
        .and_then(|param| param.child("value"))
        .ok_or(XmlRpcError::Malformed)?;
    let value = parse_value(value)?;
    if is_fault_struct(&value) {
        return Err(XmlRpcError::Fault {
            code: value.get("faultCode").as_i32(),
            message: value.get("faultString").to_string_value(),
        });
    }
    Ok(value)
}

/// Tranquillity's `xmlrpc.dll` writes `XmlRpcResponse.SetFault` as an
/// ordinary parameter: a struct of exactly `faultCode` and `faultString`
/// (TB257, `fixtures/login/reply-fault.xml`).
fn is_fault_struct(value: &Llsd) -> bool {
    value.len() == 2 && value.has("faultCode") && value.has("faultString")
}

/// Decode one `<value>`. Text with no type element is a string.
fn parse_value(value: &Element) -> Result<Llsd, XmlRpcError> {
    let Some(typed) = value.elements().next() else {
        return Ok(Llsd::String(value.text()));
    };
    let text = typed.text();
    Ok(match typed.name.as_str() {
        "string" => Llsd::String(text),
        "i4" | "int" => Llsd::Integer(text.trim().parse().map_err(|_| XmlRpcError::Malformed)?),
        "boolean" => match text.trim() {
            "1" | "true" => Llsd::Boolean(true),
            "0" | "false" => Llsd::Boolean(false),
            _ => return Err(XmlRpcError::Malformed),
        },
        "double" => Llsd::Real(text.trim().parse().map_err(|_| XmlRpcError::Malformed)?),
        "base64" => Llsd::Binary(
            base64::engine::general_purpose::STANDARD
                .decode(text.split_ascii_whitespace().collect::<String>())
                .map_err(|_| XmlRpcError::Malformed)?,
        ),
        "dateTime.iso8601" => Llsd::String(text),
        "nil" => Llsd::Undef,
        "array" => {
            let data = typed.child("data").ok_or(XmlRpcError::Malformed)?;
            let mut items = Vec::new();
            for item in data.elements() {
                if item.name != "value" {
                    return Err(XmlRpcError::Malformed);
                }
                items.push(parse_value(item)?);
            }
            Llsd::Array(items)
        }
        "struct" => {
            let mut members = Map::new();
            for member in typed.elements() {
                if member.name != "member" {
                    return Err(XmlRpcError::Malformed);
                }
                let name = member.child("name").ok_or(XmlRpcError::Malformed)?.text();
                let item = member.child("value").ok_or(XmlRpcError::Malformed)?;
                members.insert(name, parse_value(item)?);
            }
            Llsd::Map(members)
        }
        _ => return Err(XmlRpcError::Malformed),
    })
}

#[cfg(test)]
#[path = "xmlrpc_tests.rs"]
mod tests;
