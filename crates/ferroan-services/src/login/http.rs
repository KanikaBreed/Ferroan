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
//   Source/OpenSim.Framework.Servers.HttpServer/BaseHttpServer.cs (604-700, 1133-1287, 1497-1521)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The root of the login listener: `BaseHttpServer`'s dispatch for the
//! paths `UriPath == "/"` and the two serving modes the login connector
//! registers (LLLoginServiceInConnector.cs 111–113).
//!
//! The pin switches on the whole `Content-Type` header value — it strips no
//! parameters — and the two content types it knows are
//! `application/llsd+xml`, which runs the LLSD handler, and everything else,
//! which runs the XML-RPC handler (BaseHttpServer.cs 659–690). The
//! `application/json-rpc` mode belongs to the json-rpc surface (P1.11d),
//! which this build does not serve yet; the root answers it the 404 the pin
//! answers a request its handlers cannot take, and
//! `docs/found/Q36a.md` records the gap.
//!
//! The XML-RPC mode keeps the pin's order: the empty stream is the 404
//! (1143–1147), the `Content-Encoding` or `X-Content-Encoding` header equal
//! to `gzip` selects the decompressor (1156–1173), a body the deserializer
//! refuses is the logged 404 (1176–1198), a whitespace method name is the
//! 404 (1201–1202), a method nobody registered is the `-32601` fault with
//! no CORS header (1264–1271), and a handler that throws is the `-32603`
//! fault whose address is the connection's own, never the forwarded-for one
//! (1247–1262). A reply the handler answers is `text/xml`, 200, and carries
//! `Access-Control-Allow-Origin: *` — the found branch adds that header
//! whether the reply is a value or a fault (1261).
//!
//! Before that dispatch the pin appends three params — the caller endpoint,
//! `request.Url` and the `X-Forwarded-For` header (1218–1233) — and the
//! dispatch here builds the same three: the caller marked when the request
//! carries `X-SecondLife-Shard`, the marker `ScriptRequestEndPoint.Of` tests,
//! and the header null when the request carried none. Which value a handler's
//! `Params[0]` and `Params[3]` then hold depends on how many params the wire
//! carried; `handlers.rs` carries the rule and
//! `fixtures/login/request-appended-params.json` the recordings.
//!
//! The LLSD mode is the pin's catch-all: a body that does not decode, a
//! request that is not a map, and a handler that throws all answer 400 with
//! no body (1497–1521); a reply is 200 `application/llsd+xml` with the
//! informal LLSD XML serialization.
//!
//! Two bounds and one listener rule are this build's, and
//! `docs/found/Q36a.md` records each: the pin reads the request stream
//! without a bound, so both modes bound it at 1 MiB under `http.post-body`
//! and report the refusal only for a body past that bound; a read the
//! stream fails for another reason — a client that went away mid-body — is
//! logged and answered the 500 the pin's generic request-read path attempts,
//! its own `SocketException` and `IOException` paths (855–870) logging and
//! sending nothing; the pin's `GZipStream` constructor catch (the
//! 400 at 1168–1172) never fires on a stream the server handed it, so a
//! corrupt body answers the 404 the decode catch answers; and the peer
//! address arrives through axum's connect-info, which the mount must supply
//! (`ferroan-region`'s `into_make_service_with_connect_info` is the pattern)
//! because the pin reads `request.RemoteIPEndPoint` itself.
//!
//! The listener-level rules the pin applies before this dispatch — the
//! `OPTIONS` 200 with its CORS headers, and the `KeepAlive` flag on the
//! response — belong to the whole Robust listener, not to the login
//! surface; the router here answers `OPTIONS` through the content-type
//! switch and leaves connection keep-alive to the server.

use std::io::Read as _;
use std::net::SocketAddr;
use std::sync::Arc;

use axum::{
    Router,
    body::{Body, Bytes},
    extract::{ConnectInfo, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::any,
};
use ferroan_http::{ReplyBody, parse_call, serialize_reply};
use ferroan_llsd::{from_xml, to_xml};
use flate2::read::GzDecoder;
use futures_util::{Stream, StreamExt as _};

use super::handlers::{Appended, LLLoginHandlers};
use super::service::LoginService;

/// The bound `docs/LIMITS.md` lists as `http.post-body`: 1 MiB, applied to
/// the wire body and to the decompressed one alike, in both modes. The
/// region's HTTP surface carries the same bound under the same id.
const MAX_BODY: usize = 1024 * 1024;

/// The login router over one login service and one `HasProxy` flag: the
/// pin's `LLLoginHandlers(m_LoginService, m_Proxy)` pairing (111).
#[derive(Clone)]
pub struct LoginHttp {
    service: Arc<dyn LoginService>,
    proxy: bool,
}

impl LoginHttp {
    /// The router holder the tests and, when the native service lands,
    /// `ferroan-robust` construct.
    pub fn new(service: Arc<dyn LoginService>, proxy: bool) -> Self {
        Self { service, proxy }
    }

    /// The service the handlers call.
    pub fn service(&self) -> &dyn LoginService {
        self.service.as_ref()
    }

    /// `HasProxy`: whether the classified address is the forwarded-for one.
    pub fn proxy(&self) -> bool {
        self.proxy
    }

    /// The root route. Serve it with connect-info so the peer address is
    /// available — the module doc's last paragraph.
    pub fn into_router(self) -> Router {
        Router::new().route("/", any(login_root)).with_state(self)
    }
}

/// The root dispatch: the whole `Content-Type` value picks the mode
/// (BaseHttpServer.cs 659–690).
async fn login_root(
    State(http): State<LoginHttp>,
    connect_info: ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let peer = connect_info.0;
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    match content_type {
        // The json-rpc surface is P1.11d's; this build answers it the 404
        // and records the gap (docs/found/Q36a.md).
        "application/json-rpc" => not_found(),
        "application/llsd+xml" => llsd_login(&http, peer, body).await,
        _ => xml_rpc_login(&http, peer, &headers, body).await,
    }
}

/// The LLSD mode (1497–1521): everything the pin catches answers 400 with
/// no body.
async fn llsd_login(http: &LoginHttp, peer: SocketAddr, body: Body) -> Response {
    let bytes = match read_body(body).await {
        Ok(bytes) => bytes,
        Err(failure) => return body_answer(failure),
    };
    let Ok(llsd) = from_xml(&bytes) else {
        return bad_request();
    };
    if !llsd.is_map() {
        return bad_request();
    }
    let handlers = LLLoginHandlers::new(http.service.as_ref(), http.proxy);
    let Ok(reply) = handlers.handle_llsd_login(&llsd, peer) else {
        return bad_request();
    };
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/llsd+xml")],
        to_xml(&reply),
    )
        .into_response()
}

/// The XML-RPC mode (1133–1287), in the pin's order.
async fn xml_rpc_login(
    http: &LoginHttp,
    peer: SocketAddr,
    headers: &HeaderMap,
    body: Body,
) -> Response {
    let gzip = headers
        .get(header::CONTENT_ENCODING)
        .is_some_and(|value| value == "gzip")
        || headers
            .get("x-content-encoding")
            .is_some_and(|value| value == "gzip");
    let bytes = match read_body(body).await {
        Ok(bytes) => bytes,
        Err(failure) => return body_answer(failure),
    };
    // 1143–1147: the empty stream is the 404 the response already carries.
    if bytes.is_empty() {
        return not_found();
    }
    let bytes = if gzip {
        match gunzip(&bytes) {
            Ok(decoded) => decoded,
            Err(Gunzip::TooLarge) => return payload_too_large(),
            // 1176–1198: the decode failure is the logged 404. The pin's
            // GZipStream constructor catch (1168–1172) never fires on a
            // stream the server handed it, so the corrupt body reaches the
            // deserializer's catch, and so does this.
            Err(Gunzip::Corrupt) => {
                tracing::warn!("[BASE HTTP SERVER]: Fail to decode gzip XMLRPC request {peer}");
                return not_found();
            }
        }
    } else {
        bytes
    };
    let Ok(call) = parse_call(&bytes) else {
        // The pin logs the deserializer's own message; the shape is not
        // wire, and the 404 is.
        tracing::warn!("[BASE HTTP SERVER]: Fail to decode XMLRPC request {peer}");
        return not_found();
    };
    // 1201–1202: a whitespace method name is the 404.
    if call.method.trim().is_empty() {
        return not_found();
    }
    let handlers = LLLoginHandlers::new(http.service.as_ref(), http.proxy);
    // 1218–1233: the three values BaseHttpServer appends after the wire
    // params before it dispatches. The caller is a ScriptRequestEndPoint when
    // the request carries the script marker (ScriptRequestEndPoint.cs
    // 47–53), and the header is null when the request carried none.
    let appended = Appended {
        marked: headers.contains_key("x-secondlife-shard"),
        xff: headers
            .get("x-forwarded-for")
            .and_then(|value| value.to_str().ok()),
    };
    let reply = match call.method.as_str() {
        "login_to_simulator" => handlers.handle_xmlrpc_login(&call.params, peer, &appended),
        "set_login_level" => handlers.handle_xmlrpc_set_login_level(&call.params, peer, &appended),
        // 1264–1271: the not-found fault, and no CORS header with it.
        _ => return serialize(ReplyBody::method_not_found(&call.method), false),
    };
    match reply {
        Ok(value) => serialize(ReplyBody::Param(value), true),
        // 1247–1262: the handler's throw, whose address is the connection's
        // own (RemoteIPEndPoint.Address), never the forwarded-for one.
        Err(message) => serialize(
            ReplyBody::handler_fault(&call.method, &peer.ip().to_string(), &message),
            true,
        ),
    }
}

/// The read's two failures, told apart: the bound's own, at the size that
/// breached it, and a stream that failed for another reason.
#[derive(Debug)]
enum BodyFailure {
    /// Past the bound.
    TooLarge(u64),
    /// The transport's own error: a client that went away mid-body.
    Failed,
}

/// The read's failure as the dispatch answers it. The bound's is the 413
/// with its counted refusal at the size that breached it; a stream's own
/// failure is logged and answered the 500, because the pin logs a failed
/// request read and answers nothing on its `SocketException` and
/// `IOException` paths while attempting the 500 on its generic one
/// (`BaseHttpServer.cs` 855–870 at Pin10) — and an axum handler must return
/// a response, where on a connection the client has dropped nobody reads it,
/// which the pin's own note at 857–860 says happens spuriously on Linux.
fn body_answer(failure: BodyFailure) -> Response {
    match failure {
        BodyFailure::TooLarge(observed) => {
            refuse_wire_body(observed);
            payload_too_large()
        }
        BodyFailure::Failed => {
            tracing::warn!("[BASE HTTP SERVER]: HandleRequest threw a failed request body read");
            internal_error()
        }
    }
}

/// The bounded read both modes make, over the body's chunk stream, so the
/// bound's own refusal is told from a failure of the stream. The pin reads
/// the stream without a bound; this build bounds it and reports the refusal
/// under `http.post-body`, as the region's surface reports its own. The
/// bound is checked before each copy, so it holds and the size the refusal
/// reports is the one that breached it — and since the read stops there,
/// that size is the body's length's floor and not its exact length.
async fn read_wire_body<S, E>(stream: S) -> Result<Vec<u8>, BodyFailure>
where
    S: Stream<Item = Result<Bytes, E>>,
{
    let mut bytes = Vec::new();
    // Pinned rather than bounded Unpin: `Pin<&mut S>` is a Stream and
    // is Unpin itself, so the read takes any stream the body gives.
    let mut pinned = std::pin::pin!(stream);
    while let Some(chunk) = pinned.as_mut().next().await {
        let chunk = chunk.map_err(|_| BodyFailure::Failed)?;
        // Saturating, so the bound the doc above promises holds by
        // construction and not by an argument about how small a chunk the
        // stream can hand over: `bytes.len()` is at most `MAX_BODY` once
        // this check has run once, and the sum is what is compared.
        let total = bytes.len().saturating_add(chunk.len());
        if total > MAX_BODY {
            return Err(BodyFailure::TooLarge(total as u64));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

/// The router's body, as the chunk stream the read takes.
async fn read_body(body: Body) -> Result<Vec<u8>, BodyFailure> {
    read_wire_body(body.into_data_stream()).await
}

/// The decompression failure, split the way the dispatch splits it.
enum Gunzip {
    /// The decoder could not read the body: the pin's logged 404.
    Corrupt,
    /// The decoded body passed the bound: the 413, reported.
    TooLarge,
}

fn gunzip(bytes: &[u8]) -> Result<Vec<u8>, Gunzip> {
    let mut decoded = Vec::new();
    if GzDecoder::new(bytes)
        .take((MAX_BODY + 1) as u64)
        .read_to_end(&mut decoded)
        .is_err()
    {
        return Err(Gunzip::Corrupt);
    }
    if decoded.len() > MAX_BODY {
        ferroan_diag::refuse(
            ferroan_diag::HTTP_POST_BODY,
            ferroan_diag::Kind::Hard,
            MAX_BODY as u64,
            decoded.len() as u64,
            "/",
        );
        return Err(Gunzip::TooLarge);
    }
    Ok(decoded)
}

/// The 200 reply: `text/xml`, and the CORS header on the found branch only.
fn serialize(body: ReplyBody, cors: bool) -> Response {
    let bytes = serialize_reply(&body);
    if cors {
        (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "text/xml"),
                (header::ACCESS_CONTROL_ALLOW_ORIGIN, "*"),
            ],
            bytes,
        )
            .into_response()
    } else {
        (StatusCode::OK, [(header::CONTENT_TYPE, "text/xml")], bytes).into_response()
    }
}

fn not_found() -> Response {
    (StatusCode::NOT_FOUND, Vec::<u8>::new()).into_response()
}

fn bad_request() -> Response {
    (StatusCode::BAD_REQUEST, Vec::<u8>::new()).into_response()
}

/// The refusal for a wire body that passed the bound, at the size that
/// breached it. The decompressed bound reports the decoded length at its
/// own site ([`gunzip`]), so the two never count one request twice.
fn refuse_wire_body(observed: u64) {
    ferroan_diag::refuse(
        ferroan_diag::HTTP_POST_BODY,
        ferroan_diag::Kind::Hard,
        MAX_BODY as u64,
        observed,
        "/",
    );
}

fn payload_too_large() -> Response {
    (StatusCode::PAYLOAD_TOO_LARGE, Vec::<u8>::new()).into_response()
}

/// The 500 the pin's generic request-read path attempts (`BaseHttpServer.cs`
/// 870–879 at Pin10): a read that failed for a reason that is not the bound.
fn internal_error() -> Response {
    (StatusCode::INTERNAL_SERVER_ERROR, Vec::<u8>::new()).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The refusal counter the tests below must not move by accident. Two of
    /// them raise it and one measures its delta, and cargo runs one binary's
    /// tests in parallel, so every test that touches it takes this lock
    /// first: a delta assertion on a process-global counter is only sound
    /// where no concurrent test raises the same id. The lock is tokio's
    /// because a std guard held across an await point is a lint this
    /// workspace denies.
    static COUNTER: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    /// The counted refusal's own metric line.
    fn refuse_hits() -> u64 {
        let prefix = "ferroan_limit_hits_total{limit=\"http.post-body\",action=\"refuse\"} ";
        ferroan_diag::metrics()
            .lines()
            .find_map(|line| line.strip_prefix(prefix)?.parse().ok())
            .unwrap_or(0)
    }

    /// A chunk stream whose first chunk fails: the transport error a client
    /// that went away mid-request produces, and not a breach of the bound.
    /// `Send` because `axum::body::Body::from_stream` asks for it, which is
    /// what lets the test below drive a real body and not a bare stream.
    fn failing() -> impl Stream<Item = Result<Bytes, std::io::Error>> + Send {
        futures_util::stream::once(async {
            Err(std::io::Error::new(
                std::io::ErrorKind::ConnectionReset,
                "the client went away mid-body",
            ))
        })
    }

    /// A body within the bound reads whole, bytes for bytes.
    #[tokio::test]
    async fn a_body_within_the_bound_reads_whole() {
        let bytes = read_body(Body::from(b"<methodCall/>".to_vec()))
            .await
            .expect("within the bound");
        assert_eq!(bytes, b"<methodCall/>");
    }

    /// A body past the bound is the bound's failure at the size that breached
    /// it, answered 413 and counted once. The second half arrives in two
    /// chunks, so the reported size is the one that breached and not a
    /// constant, and the read stops there rather than collecting the body.
    #[tokio::test]
    async fn a_body_past_the_bound_is_the_413_and_counted() {
        let _counter = COUNTER.lock().await;
        let before = refuse_hits();
        let failure = read_body(Body::from(vec![b'A'; MAX_BODY + 1]))
            .await
            .expect_err("past the bound");
        assert!(
            matches!(failure, BodyFailure::TooLarge(observed) if observed == (MAX_BODY + 1) as u64),
            "the size that breached, not a constant: {failure:?}"
        );
        assert_eq!(body_answer(failure).status(), StatusCode::PAYLOAD_TOO_LARGE);
        let chunks: Vec<Result<Bytes, std::io::Error>> = vec![
            Ok(Bytes::from(vec![b'A'; MAX_BODY])),
            Ok(Bytes::from(vec![b'B'; 10])),
        ];
        let failure = read_wire_body(futures_util::stream::iter(chunks))
            .await
            .expect_err("past the bound on the second chunk");
        assert!(
            matches!(failure, BodyFailure::TooLarge(observed) if observed == (MAX_BODY + 10) as u64),
            "the two chunks' total, not the first chunk's: {failure:?}"
        );
        assert_eq!(body_answer(failure).status(), StatusCode::PAYLOAD_TOO_LARGE);
        assert_eq!(refuse_hits(), before + 2, "each breach is counted once");
    }

    /// A read the stream failed is the bound's failure nowhere: it is the
    /// logged 500 and NOT the bound's refusal, so the counter must not move
    /// for a client that went away.
    ///
    /// Driven through a real `axum::body::Body` and not a bare stream, so
    /// what is proved is the router's own path: axum's router boxes hyper's
    /// request body with `Body::new`, whose `B::Error: Into<BoxError>` bound
    /// keeps the error, `Body`'s error type is `axum_core::Error` and not
    /// `Infall`, and the data stream's `poll_next` propagates a frame error
    /// with a `?`. A transport failure therefore arrives at this read as an
    /// `Err` and not as a close, and `axum::body::Body::from_stream` boxes
    /// this one the same way.
    #[tokio::test]
    async fn a_failed_read_is_the_logged_500_and_not_a_refusal() {
        let _counter = COUNTER.lock().await;
        let before = refuse_hits();
        let failure = read_body(Body::from_stream(failing()))
            .await
            .expect_err("the stream failed");
        assert!(matches!(failure, BodyFailure::Failed), "{failure:?}");
        assert_eq!(
            body_answer(failure).status(),
            StatusCode::INTERNAL_SERVER_ERROR
        );
        assert_eq!(
            refuse_hits(),
            before,
            "a stream failure is not a breach of the bound"
        );
    }
}
