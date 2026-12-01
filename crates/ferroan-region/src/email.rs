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
//   Source/OpenSim.Region.CoreModules/Scripting/EMailModules/EmailModule.cs
//   Source/OpenSim.Region.Framework/Interfaces/IEmailModule.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! Object mail for `llEmail` and `llTargetedEmail`.
//!
//! The script calls stay on a later row. This module is the sender those calls
//! use: owner, prim, and SMTP throttles, the local queue, and the message a
//! recording sink keeps instead of MailKit. Nothing is opened on the network.
//! A prim that is not in this instance, with external object mail enabled, is
//! the pin's unfinished cross-region arm and is not delivered.
//!
//! Mailbox text is accepted when it matches MimeKit 4.18.2 `MailboxAddress`
//! on the fixture strings. The comparison oracle calls MimeKit; this file does
//! not.

use std::collections::{BTreeMap, BTreeSet};

use ferroan_diag::{Kind, refuse};
use uuid::Uuid;

/// Pin `address.Length` cap after trim (`EmailModule.cs` 382).
pub const ADDRESS_CHAR_CAP: usize = 320;
/// Pin default `email_max_size` (`EmailModule.cs` 98).
pub const MESSAGE_CHAR_DEFAULT: i32 = 4096;
/// Pin floor for `email_max_size` (`EmailModule.cs` 191).
pub const MESSAGE_CHAR_MIN: i32 = 256;
/// Pin ceiling for `email_max_size` (`EmailModule.cs` 191).
pub const MESSAGE_CHAR_MAX: i32 = 1_000_000;
/// Pin default queue length (`EmailModule.cs` 72).
pub const QUEUE_DEFAULT: i32 = 50;
/// Ferroan cap. The pin does not limit throttle keys.
pub const THROTTLE_KEY_CAP: usize = 4_096;
/// Ferroan cap. The pin does not limit mailboxes.
pub const MAILBOX_CAP: usize = 100_000;

const ROUTE: &str = "email";

/// Which outside size was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bound {
    Address,
    Message,
    Queue,
    ThrottleKeys,
    Mailboxes,
}

/// One queued object message. `num_left` is set when it is dequeued.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Email {
    pub time: String,
    pub sender: String,
    pub subject: String,
    pub message: String,
    pub num_left: i32,
}

/// A mailbox the fixture's MimeKit build accepted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mailbox {
    /// `MailboxAddress.ToString()`.
    pub text: String,
    /// `MailboxAddress.Address`.
    pub address: String,
}

/// SMTP payload the pin would hand to MailKit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SmtpRecord {
    pub from: String,
    pub to: String,
    pub address: String,
    pub subject: String,
    pub body: String,
    pub owner_id: String,
    pub task_id: String,
}

/// Post-`Initialise` settings. Host resolution has already succeeded.
///
/// `smtp_addr_per_hour` is the cap from `GetInt("MailsToSMTPAddressPerHour",
/// primPerHour)` (`EmailModule.cs` 152). `smtp_addr_rate_per_hour` is the
/// numerator of the rate, which the pin sets from the prim hourly cap
/// (`EmailModule.cs` 153), not from the SMTP cap.
#[derive(Clone, Debug)]
pub struct EmailConfig {
    pub enabled: bool,
    pub host_name: String,
    pub inter_object_host: String,
    pub external_objects: bool,
    pub smtp: bool,
    pub owner_per_hour: i32,
    pub prim_per_hour: i32,
    pub smtp_per_day: i32,
    pub smtp_addr_per_hour: i32,
    pub smtp_addr_rate_per_hour: i32,
    pub max_email_size: i32,
    pub max_queue: i32,
    pub queue_timeout: f64,
    pub smtp_from: Option<String>,
    pub start: f64,
}

/// Whether a queue key exists, and whether its list is the pin's null.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueueState {
    Missing,
    Null,
    Count(usize),
}

#[derive(Clone, Copy, Debug)]
struct Throttle {
    last: f64,
    count: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Token {
    Allowed,
    Blocked,
    Limited,
}

/// The region email module after a successful `Initialise`.
#[derive(Clone, Debug)]
pub struct EmailModule {
    enabled: bool,
    host_name: String,
    inter_object_host: String,
    check_spec_name: bool,
    external_objects: bool,
    smtp: bool,
    owner_per_hour: f64,
    owner_rate: f64,
    prim_per_hour: f64,
    prim_rate: f64,
    smtp_per_day: f64,
    smtp_rate: f64,
    smtp_addr_per_hour: f64,
    smtp_addr_rate: f64,
    max_email_size: i32,
    max_queue: i32,
    queue_timeout: f64,
    smtp_from: Option<Mailbox>,
    queues: BTreeMap<Uuid, Option<Vec<Email>>>,
    last_get: BTreeMap<Uuid, f64>,
    owners: BTreeMap<Uuid, Throttle>,
    prims: BTreeMap<String, Throttle>,
    smtp_addrs: BTreeMap<String, Throttle>,
    next_queues: f64,
    next_owners: f64,
    next_prims: f64,
    next_smtp_addrs: f64,
    smtp_last: f64,
    smtp_count: f64,
    sent: Vec<SmtpRecord>,
}

/// Facts for one `SendEmail`. The prim name, position text, and region text
/// are already the strings `resolveNamePositionRegionName` would return.
#[derive(Clone, Copy)]
pub struct SendRequest<'a> {
    pub object_id: Uuid,
    pub owner_id: Uuid,
    pub address: &'a str,
    pub subject: &'a str,
    pub body: &'a str,
    pub name: &'a str,
    pub position: &'a str,
    pub region: &'a str,
    pub present: bool,
    pub now: f64,
    pub unix_time: i64,
    pub local: &'a BTreeSet<Uuid>,
}

impl EmailModule {
    /// Build the module. `None` when `smtp_from` is set and MimeKit's strict
    /// parse (`AllowAddressesWithoutDomain` false) would reject it, which is
    /// `Initialise` returning before `m_Enabled` (`EmailModule.cs` 168–171).
    pub fn new(config: EmailConfig) -> Option<Self> {
        let smtp_from = match config.smtp_from.as_deref() {
            None => None,
            Some(text) => Some(mailbox_strict(text)?),
        };
        let max_email_size = clamp_size(config.max_email_size);
        let start = config.start;
        Some(Self {
            enabled: config.enabled,
            host_name: config.host_name,
            check_spec_name: config.inter_object_host != "lsl.secondlife.com",
            inter_object_host: config.inter_object_host,
            external_objects: config.external_objects,
            smtp: config.smtp,
            owner_per_hour: f64::from(config.owner_per_hour),
            owner_rate: f64::from(config.owner_per_hour) / 3600.0,
            prim_per_hour: f64::from(config.prim_per_hour),
            prim_rate: f64::from(config.prim_per_hour) / 3600.0,
            smtp_per_day: f64::from(config.smtp_per_day),
            smtp_rate: f64::from(config.smtp_per_day) / 86400.0,
            smtp_addr_per_hour: f64::from(config.smtp_addr_per_hour),
            smtp_addr_rate: f64::from(config.smtp_addr_rate_per_hour) / 3600.0,
            max_email_size,
            max_queue: config.max_queue,
            queue_timeout: config.queue_timeout,
            smtp_from,
            queues: BTreeMap::new(),
            last_get: BTreeMap::new(),
            owners: BTreeMap::new(),
            prims: BTreeMap::new(),
            smtp_addrs: BTreeMap::new(),
            next_queues: start + config.queue_timeout,
            next_owners: start + 3600.0,
            next_prims: start + 3600.0,
            next_smtp_addrs: start + 3600.0,
            smtp_last: start,
            smtp_count: f64::from(config.smtp_per_day),
            sent: Vec::new(),
        })
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn max_email_size(&self) -> i32 {
        self.max_email_size
    }

    /// `AddPartMailBox`. Ignored when the module is not enabled.
    pub fn add_mailbox(&mut self, object_id: Uuid) -> Result<(), Bound> {
        if !self.enabled {
            return Ok(());
        }
        if self.queues.contains_key(&object_id) {
            return Ok(());
        }
        if self.queues.len() >= MAILBOX_CAP {
            refuse(
                ferroan_diag::EMAIL_MAILBOXES,
                Kind::Hard,
                MAILBOX_CAP as u64,
                (self.queues.len() + 1) as u64,
                ROUTE,
            );
            return Err(Bound::Mailboxes);
        }
        self.queues.insert(object_id, None);
        Ok(())
    }

    /// `RemovePartMailBox`. Ignored when the module is not enabled.
    pub fn remove_mailbox(&mut self, object_id: Uuid) {
        if !self.enabled {
            return;
        }
        self.last_get.remove(&object_id);
        self.queues.remove(&object_id);
    }

    /// `InsertEmail`. A missing mailbox is a no-op. A null list takes one item
    /// without the length check (`EmailModule.cs` 298–302).
    pub fn insert_email(&mut self, to: Uuid, email: Email, now: f64) -> Result<bool, Bound> {
        let Some(slot) = self.queues.get_mut(&to) else {
            return Ok(false);
        };
        match slot {
            None => {
                *slot = Some(vec![email]);
            }
            Some(list) => {
                if list.len() >= nonneg_queue(self.max_queue) {
                    refuse(
                        ferroan_diag::EMAIL_QUEUE,
                        Kind::Hard,
                        nonneg_u64(self.max_queue),
                        (list.len() + 1) as u64,
                        ROUTE,
                    );
                    return Err(Bound::Queue);
                }
                list.push(email);
            }
        }
        self.last_get.insert(to, now + self.queue_timeout);
        Ok(true)
    }

    /// `SendEmail`. The outcome names match the comparison oracle.
    pub fn send(&mut self, req: SendRequest<'_>) -> Result<&'static str, Bound> {
        let address = req.address.trim();
        if address.is_empty() {
            return Ok("empty");
        }
        let address_chars = utf16_len(address);
        if address_chars > ADDRESS_CHAR_CAP {
            refuse(
                ferroan_diag::EMAIL_ADDRESS_CHARS,
                Kind::Hard,
                ADDRESS_CHAR_CAP as u64,
                address_chars as u64,
                ROUTE,
            );
            return Err(Bound::Address);
        }
        if !self.take_owner(req.owner_id, req.now)? {
            return Ok("owner");
        }
        let Some(mail_to) = mailbox_loose(address) else {
            return Ok("mailbox");
        };
        let message_chars = utf16_len(req.subject) + utf16_len(req.body);
        if message_chars > nonneg_queue(self.max_email_size) {
            refuse(
                ferroan_diag::EMAIL_MESSAGE_CHARS,
                Kind::Hard,
                nonneg_u64(self.max_email_size),
                message_chars as u64,
                ROUTE,
            );
            return Err(Bound::Message);
        }
        if !req.present {
            return Ok("noprim");
        }
        let lower = culture_lower(address);
        if !self.inter_object(address) {
            return self.send_smtp(req, &mail_to, &lower);
        }
        self.send_inter(req, &lower)
    }

    /// `GetNextEmail`.
    pub fn get_next(
        &mut self,
        object_id: Uuid,
        sender: &str,
        subject: &str,
        now: f64,
    ) -> Option<Email> {
        self.expire_owners(now);
        self.expire_prims(now);
        self.expire_smtp_addrs(now);
        self.last_get.insert(object_id, now + self.queue_timeout);
        self.expire_queues(now);
        let taken = {
            let Some(Some(list)) = self.queues.get_mut(&object_id) else {
                return None;
            };
            if list.is_empty() {
                return None;
            }
            let index = list
                .iter()
                .position(|email| email_matches(sender, subject, &email.sender, &email.subject))?;
            let last = list.len() == 1;
            let mut email = list.remove(index);
            if last {
                email.num_left = 0;
            } else {
                email.num_left = i32::try_from(list.len()).unwrap_or(i32::MAX);
            }
            (email, last)
        };
        if taken.1 {
            self.queues.insert(object_id, None);
            self.last_get.remove(&object_id);
        }
        Some(taken.0)
    }

    pub fn queue(&self, object_id: Uuid) -> QueueState {
        match self.queues.get(&object_id) {
            None => QueueState::Missing,
            Some(None) => QueueState::Null,
            Some(Some(list)) => QueueState::Count(list.len()),
        }
    }

    pub fn last_present(&self, object_id: Uuid) -> bool {
        self.last_get.contains_key(&object_id)
    }

    pub fn owner_bits(&self, owner: Uuid) -> Option<u64> {
        self.owners.get(&owner).map(|row| row.count.to_bits())
    }

    pub fn smtp_bits(&self) -> u64 {
        self.smtp_count.to_bits()
    }

    pub fn prim_bits(&self, address: &str) -> Option<u64> {
        let key = culture_lower(address.trim());
        self.prims.get(&key).map(|row| row.count.to_bits())
    }

    pub fn smtp_addr_bits(&self, address: &str) -> Option<u64> {
        let key = culture_lower(address.trim());
        self.smtp_addrs.get(&key).map(|row| row.count.to_bits())
    }

    pub fn last_smtp(&self) -> Option<&SmtpRecord> {
        self.sent.last()
    }

    fn inter_object(&self, address: &str) -> bool {
        ends_with_ignore_ascii(address, &self.inter_object_host)
            || (self.check_spec_name && ends_with_ignore_ascii(address, "lsl.secondlife.com"))
    }

    fn send_smtp(
        &mut self,
        req: SendRequest<'_>,
        mail_to: &Mailbox,
        lower: &str,
    ) -> Result<&'static str, Bound> {
        if !self.smtp {
            return Ok("smtpoff");
        }
        if !self.take_smtp_day(req.now) {
            return Ok("smtpday");
        }
        match take_mapped(
            &mut self.smtp_addrs,
            lower.to_owned(),
            req.now,
            self.smtp_addr_rate,
            self.smtp_addr_per_hour,
        ) {
            Token::Blocked => return Ok("smtpaddr"),
            Token::Limited => {
                refuse_keys(self.smtp_addrs.len());
                return Err(Bound::ThrottleKeys);
            }
            Token::Allowed => {}
        }
        let object_text = req.object_id.to_string();
        let (from, subject) = if let Some(from) = &self.smtp_from {
            (
                from.text.clone(),
                format!("(OSObj{object_text}) {}", req.subject),
            )
        } else {
            let raw = format!("{object_text}@{}", self.host_name);
            let Some(parsed) = mailbox_loose(&raw) else {
                return Ok("smtpfail");
            };
            (parsed.text, req.subject.to_owned())
        };
        self.sent.push(SmtpRecord {
            from,
            to: mail_to.text.clone(),
            address: mail_to.address.clone(),
            subject,
            body: object_body(req.name, req.region, req.position, req.body),
            owner_id: req.owner_id.to_string(),
            task_id: object_text,
        });
        Ok("smtp")
    }

    fn send_inter(&mut self, req: SendRequest<'_>, lower: &str) -> Result<&'static str, Bound> {
        match take_mapped(
            &mut self.prims,
            lower.to_owned(),
            req.now,
            self.prim_rate,
            self.prim_per_hour,
        ) {
            Token::Blocked => return Ok("prim"),
            Token::Limited => {
                refuse_keys(self.prims.len());
                return Err(Bound::ThrottleKeys);
            }
            Token::Allowed => {}
        }
        let Some(at) = req.address.trim().find('@') else {
            return Ok("noat");
        };
        let local = &req.address.trim()[..at];
        // `UUID.TryParse` (`EmailModule.cs` 545): dashed or compact hex. Braces
        // and `urn:uuid:` are not ids. The zero UUID is an id.
        let Some(to_id) = inter_object_id(local) else {
            return Ok("nouuid");
        };
        let email = Email {
            time: req.unix_time.to_string(),
            subject: req.subject.to_owned(),
            sender: format!("{}@{}", req.object_id, self.inter_object_host),
            message: object_body(req.name, req.region, req.position, req.body),
            num_left: 0,
        };
        if req.local.contains(&to_id) {
            return match self.insert_email(to_id, email, req.now) {
                Ok(true) => Ok("queued"),
                Ok(false) => Ok("nomailbox"),
                Err(bound) => Err(bound),
            };
        }
        if !self.external_objects {
            return Ok("externaloff");
        }
        // EmailModule.cs 566: the other-region send is unfinished.
        Ok("external")
    }

    fn take_owner(&mut self, owner: Uuid, now: f64) -> Result<bool, Bound> {
        match take_mapped(
            &mut self.owners,
            owner,
            now,
            self.owner_rate,
            self.owner_per_hour,
        ) {
            Token::Allowed => Ok(true),
            Token::Blocked => Ok(false),
            Token::Limited => {
                refuse_keys(self.owners.len());
                Err(Bound::ThrottleKeys)
            }
        }
    }

    /// `(m_SMTPLastTime - now) * rate` (`EmailModule.cs` 434). Time moving
    /// forward reduces the count.
    fn take_smtp_day(&mut self, now: f64) -> bool {
        self.smtp_count += (self.smtp_last - now) * self.smtp_rate;
        self.smtp_last = now;
        if self.smtp_count > self.smtp_per_day {
            self.smtp_count = self.smtp_per_day;
        } else if self.smtp_count <= 0.0 {
            return false;
        }
        self.smtp_count -= 1.0;
        true
    }

    fn expire_owners(&mut self, now: f64) {
        expire_mapped(&mut self.owners, now, &mut self.next_owners);
    }

    fn expire_prims(&mut self, now: f64) {
        expire_mapped(&mut self.prims, now, &mut self.next_prims);
    }

    fn expire_smtp_addrs(&mut self, now: f64) {
        expire_mapped(&mut self.smtp_addrs, now, &mut self.next_smtp_addrs);
    }

    fn expire_queues(&mut self, now: f64) {
        if self.last_get.len() <= 1 || now <= self.next_queues {
            return;
        }
        let stale: Vec<Uuid> = self
            .last_get
            .iter()
            .filter(|(_, stamp)| **stamp < now)
            .map(|(id, _)| *id)
            .collect();
        for id in stale {
            self.last_get.remove(&id);
            self.queues.insert(id, None);
        }
        self.next_queues = now + self.queue_timeout;
    }
}

/// Loose `MailboxAddress.TryParse` (the overload `SendEmail` calls).
pub fn mailbox_loose(input: &str) -> Option<Mailbox> {
    parse_mailbox(input, true)
}

/// `ParserOptions.AllowAddressesWithoutDomain = false`, used for
/// `SMTP_SERVER_FROM` only.
pub fn mailbox_strict(input: &str) -> Option<Mailbox> {
    parse_mailbox(input, false)
}

fn parse_mailbox(input: &str, allow_without_domain: bool) -> Option<Mailbox> {
    if input.is_empty() || has_break(input) {
        return None;
    }
    if let Some(open) = input.find('<') {
        if !input.ends_with('>') {
            return None;
        }
        let inner = &input[open + 1..input.len() - 1];
        if inner.is_empty() || inner.contains('<') || inner.contains('>') {
            return None;
        }
        let address = addr_spec(inner, allow_without_domain)?;
        let name = input[..open].trim();
        if name.is_empty() {
            return Some(Mailbox {
                text: address.clone(),
                address,
            });
        }
        return Some(Mailbox {
            text: format!("\"{}\" <{address}>", quote_name(name)),
            address,
        });
    }
    let address = addr_spec(input, allow_without_domain)?;
    Some(Mailbox {
        text: address.clone(),
        address,
    })
}

fn addr_spec(input: &str, allow_without_domain: bool) -> Option<String> {
    if input.is_empty() || has_break(input) {
        return None;
    }
    if let Some(rest) = input.strip_prefix('"') {
        let (local, after) = quoted_local(rest)?;
        let domain = after.strip_prefix('@')?;
        if !domain_ok(domain) {
            return None;
        }
        return Some(format!("\"{local}\"@{domain}"));
    }
    if input
        .chars()
        .any(|c| c == ' ' || c == '\t' || c == '<' || c == '>')
    {
        return None;
    }
    match input.find('@') {
        None => {
            if !allow_without_domain || !atom_ok(input) {
                return None;
            }
            Some(input.to_owned())
        }
        Some(at) => {
            let local = &input[..at];
            let domain = &input[at + 1..];
            if !atom_ok(local) || !domain_ok(domain) || domain.contains('@') {
                return None;
            }
            Some(input.to_owned())
        }
    }
}

fn quoted_local(after_quote: &str) -> Option<(String, &str)> {
    let mut out = String::new();
    let mut chars = after_quote.char_indices();
    while let Some((index, ch)) = chars.next() {
        if ch == '\\' {
            let (_, escaped) = chars.next()?;
            out.push(escaped);
            continue;
        }
        if ch == '"' {
            let rest = &after_quote[index + 1..];
            return Some((out, rest));
        }
        out.push(ch);
    }
    None
}

fn atom_ok(text: &str) -> bool {
    !text.is_empty()
        && !text.starts_with('.')
        && !text.ends_with('.')
        && !text.contains("..")
        && !text.chars().any(|c| c == ' ' || c == '\t' || c == '@')
}

fn domain_ok(text: &str) -> bool {
    !text.is_empty()
        && !text.starts_with('.')
        && !text.ends_with('.')
        && !text.contains("..")
        && !text.chars().any(|c| c == ' ' || c == '\t')
}

fn quote_name(name: &str) -> String {
    name.replace('\\', "\\\\").replace('"', "\\\"")
}

fn has_break(text: &str) -> bool {
    text.chars().any(|c| c == '\n' || c == '\r' || c == '\0')
}

fn object_body(name: &str, region: &str, position: &str, body: &str) -> String {
    format!("Object-Name: {name}\nRegion: {region}\nLocal-Position: {position}\n\n{body}")
}

/// `emptySender || sender.Equals(...) && (emptySubject || subject.Equals(...))`
/// (`EmailModule.cs` 672–673). `&&` binds tighter than `||`.
fn email_matches(sender: &str, subject: &str, mail_sender: &str, mail_subject: &str) -> bool {
    if sender.is_empty() {
        return true;
    }
    eq_ignore_ascii(sender, mail_sender)
        && (subject.is_empty() || eq_ignore_ascii(subject, mail_subject))
}

fn take_mapped<K: Ord>(
    map: &mut BTreeMap<K, Throttle>,
    key: K,
    now: f64,
    rate: f64,
    cap: f64,
) -> Token {
    if let Some(row) = map.get_mut(&key) {
        row.count += (now - row.last) * rate;
        row.last = now;
        if row.count > cap {
            row.count = cap;
        } else if row.count <= 0.0 {
            return Token::Blocked;
        }
        row.count -= 1.0;
        return Token::Allowed;
    }
    if map.len() >= THROTTLE_KEY_CAP {
        // `GetNextEmail` drops a row once `lastTime` is an hour behind
        // (`EmailModule.cs` 581–594). A full map does that before refusing, so
        // an idle key does not block a new one until something calls `get_next`.
        let cutoff = now - 3600.0;
        map.retain(|_, row| row.last >= cutoff);
        if map.len() >= THROTTLE_KEY_CAP {
            return Token::Limited;
        }
    }
    map.insert(
        key,
        Throttle {
            last: now,
            count: cap,
        },
    );
    Token::Allowed
}

/// Local part of an inter-object address. `omv_uuid` returns nil for a failed
/// parse and for the zero UUID, so the zero text stays an id.
pub fn inter_object_id(local: &str) -> Option<Uuid> {
    let text = local.trim_matches(' ');
    if !matches!(text.len(), 32 | 36) {
        return None;
    }
    let id = ferroan_scene::omv_uuid(text);
    if id.is_nil() && !zero_uuid_text(text) {
        return None;
    }
    Some(id)
}

fn zero_uuid_text(text: &str) -> bool {
    text.eq_ignore_ascii_case("00000000-0000-0000-0000-000000000000")
        || text.eq_ignore_ascii_case("00000000000000000000000000000000")
}

fn expire_mapped<K: Ord + Clone>(map: &mut BTreeMap<K, Throttle>, now: f64, next: &mut f64) {
    if map.is_empty() || now <= *next {
        return;
    }
    let cutoff = now - 3600.0;
    map.retain(|_, row| row.last >= cutoff);
    *next = now + 3600.0;
}

fn refuse_keys(observed: usize) {
    refuse(
        ferroan_diag::EMAIL_THROTTLE_KEYS,
        Kind::Hard,
        THROTTLE_KEY_CAP as u64,
        (observed + 1) as u64,
        ROUTE,
    );
}

fn clamp_size(size: i32) -> i32 {
    if !(MESSAGE_CHAR_MIN..=MESSAGE_CHAR_MAX).contains(&size) {
        MESSAGE_CHAR_DEFAULT
    } else {
        size
    }
}

fn nonneg_queue(value: i32) -> usize {
    usize::try_from(value).unwrap_or(0)
}

fn nonneg_u64(value: i32) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

fn utf16_len(text: &str) -> usize {
    text.chars()
        .map(|ch| if u32::from(ch) > 0xFFFF { 2 } else { 1 })
        .sum()
}

fn culture_lower(text: &str) -> String {
    text.to_lowercase()
}

fn ends_with_ignore_ascii(value: &str, suffix: &str) -> bool {
    let value = value.as_bytes();
    let suffix = suffix.as_bytes();
    value.len() >= suffix.len() && value[value.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
}

fn eq_ignore_ascii(left: &str, right: &str) -> bool {
    left.eq_ignore_ascii_case(right)
}
