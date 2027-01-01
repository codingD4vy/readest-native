//! Nearby BookDrop: books go to other devices in the same network, and come from them, as LocalSend's protocol has it
//! (version 2, <https://github.com/localsend/protocol>), which Readest speaks, too. Who is there is told by multicast; the
//! books go over TLS, where each device has a certificate of its own that its fingerprint is of.

use crate::{Result, cloud::encode, formats, library::lock};
use aws_lc_rs::{digest, rand::SystemRandom, signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, KeyPair}};
use base64::{Engine, engine::general_purpose::STANDARD};
use rustls::{ClientConfig, ClientConnection, DigitallySignedStruct, DistinguishedName, server::danger::{ClientCertVerified, ClientCertVerifier}, ServerConfig, ServerConnection, SignatureScheme, StreamOwned, client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier}, crypto::CryptoProvider, pki_types::{CertificateDer, PrivatePkcs8KeyDer, ServerName, UnixTime}};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::{AtomicBool, Ordering::Relaxed}, mpsc},
    thread,
    time::{Duration, Instant},
};

const PORT: u16 = 53317;
const GROUP: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 167);
const PATH: &str = "/api/localsend/v2/";
/// Who says nothing for so long, though asked every second and a half, is gone.
const PRESENT: Duration = Duration::from_secs(6);
/// The reader has so long to answer.
const PATIENCE: Duration = Duration::from_secs(120);
const STUCK: Duration = Duration::from_secs(20);

/// What a device tells of itself.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Info {
    pub alias: String,
    version: String,
    pub device_model: Option<String>,
    /// `mobile`, `desktop`, `web`, `headless` or `server`.
    pub device_type: Option<String>,
    pub fingerprint: String,
    port: u16,
    protocol: String,
    download: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    announce: Option<bool>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Peer {
    pub info: Info,
    pub host: IpAddr,
    seen: Instant,
}

/// A device whose books are taken without being asked about, by the certificate it showed.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Paired {
    pub fingerprint: String,
    pub alias: String,
    pub device_model: Option<String>,
    pub paired_at: u64,
}

impl Peer {
    /// By what two of one name are told apart: the end of the address, as `#120`, and the system.
    pub fn tag(&self) -> String {
        let end = if let IpAddr::V4(ip) = self.host { format!("#{}", ip.octets()[3]) } else { String::new() };
        [Some(end), self.info.device_model.clone()].into_iter().flatten().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ")
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Offer {
    pub id: String,
    pub file_name: String,
    #[serde(default)]
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum News {
    /// Another device is there, or no longer.
    Peers,
    /// Someone wants to send these books; [`Nearby::answer`] is waited for. What isn't a book is declined already.
    /// `by`: the fingerprint of the certificate they showed the key of. One that is only said counts for nothing.
    Asks { session: String, from: String, model: Option<String>, by: Option<String>, books: Vec<Offer> },
    /// They don't any more, or it took too long.
    Withdrawn,
    Comes { done: u64, all: u64 },
    /// All that came, and whether something is missing.
    Got { files: Vec<PathBuf>, failed: usize },
    Goes { done: u64, all: u64 },
    /// So many were sent, or why not.
    Sent(std::result::Result<usize, String>),
}

/// What comes from one device at a time.
struct Session {
    id: String,
    host: IpAddr,
    answer: Option<mpsc::Sender<bool>>,
    /// Of each file its name, its token and whether it is over.
    files: HashMap<String, (Offer, String, bool)>,
    got: Vec<PathBuf>,
    done: u64,
    failed: usize,
    ended: bool,
}

struct Shared {
    me: Info,
    server: Arc<ServerConfig>,
    /// This device's certificate and its key, which others know it by.
    own: (CertificateDer<'static>, Vec<u8>),
    peers: Mutex<Vec<Peer>>,
    session: Mutex<Option<Session>>,
    socket: Option<UdpSocket>,
    stop: AtomicBool,
    /// The app is in front, so others see this device.
    seen: AtomicBool,
    cancel: AtomicBool,
    tell: Box<dyn Fn(News) + Send + Sync>,
}

pub struct Nearby(Arc<Shared>);

impl Drop for Nearby {
    fn drop(&mut self) {
        self.0.stop.store(true, Relaxed);
        self.0.cancel.store(true, Relaxed);
        // It waits for someone to come.
        let _ = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], self.0.me.port)), Duration::from_millis(200));
    }
}

// The certificate.

/// The one that `ureq` has in the app already.
#[allow(deprecated)]
fn provider() -> CryptoProvider {
    rustls::crypto::ring::default_provider()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02X}")).collect()
}

fn fingerprint(certificate: &[u8]) -> String {
    hex(digest::digest(&digest::SHA256, certificate).as_ref())
}

/// A tag, how long it is, and what is in it.
fn der(tag: u8, parts: &[&[u8]]) -> Vec<u8> {
    let inside = parts.concat();
    let mut out = vec![tag];
    match inside.len() {
        n @ 0..128 => out.push(n as u8),
        n @ 128..256 => out.extend([0x81, n as u8]),
        n => out.extend([0x82, (n >> 8) as u8, n as u8]),
    }
    out.extend(inside);
    out
}

/// A key, and a certificate for it that it signed itself.
fn new_identity() -> Result<(Vec<u8>, Vec<u8>)> {
    let random = SystemRandom::new();
    let failed = |_| "This device can't make a key.".to_owned();
    let key = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &random).map_err(failed)?;
    let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, key.as_ref()).map_err(|e| e.to_string())?;
    let oid = |bytes: &[u8]| der(6, &[bytes]);
    let how = der(0x30, &[&oid(&[0x2A, 0x86, 0x48, 0xCE, 0x3D, 4, 3, 2])]);
    let name = der(0x30, &[&der(0x31, &[&der(0x30, &[&oid(&[0x55, 4, 3]), &der(0x0C, &[b"LocalSend User"])])])]);
    let serial: Vec<u8> = uuid::Uuid::new_v4().as_bytes().iter().take(8).map(|b| b & 0x7F | 1).collect();
    let public = der(0x30, &[&der(0x30, &[&oid(&[0x2A, 0x86, 0x48, 0xCE, 0x3D, 2, 1]), &oid(&[0x2A, 0x86, 0x48, 0xCE, 0x3D, 3, 1, 7])]), &der(3, &[&[0], pair.public_key().as_ref()])]);
    let signed = der(0x30, &[
        &der(0xA0, &[&der(2, &[&[2]])]), &der(2, &[&serial]), &how, &name, &der(0x30, &[&der(0x17, &[b"200101000000Z"]), &der(0x18, &[b"20991231235959Z"])]), &name, &public,
    ]);
    let signature = pair.sign(&random, &signed).map_err(failed)?;
    Ok((key.as_ref().to_vec(), der(0x30, &[&signed, &how, &der(3, &[&[0], signature.as_ref()])])))
}

/// The one kept in this file, so that others know this device again; or a new one.
fn identity(file: &Path) -> Result<(Vec<u8>, Vec<u8>)> {
    let kept = || {
        let kept: Value = serde_json::from_slice(&fs::read(file).ok()?).ok()?;
        Some((STANDARD.decode(kept["key"].as_str()?).ok()?, STANDARD.decode(kept["certificate"].as_str()?).ok()?))
    };
    if let Some(kept) = kept() {
        return Ok(kept);
    }
    let (key, certificate) = new_identity()?;
    let mut options = fs::File::options();
    options.write(true).create(true).truncate(true);
    // For its owner only.
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let text = json!({ "key": STANDARD.encode(&key), "certificate": STANDARD.encode(&certificate) }).to_string();
    options.open(file).and_then(|mut f| f.write_all(text.as_bytes())).map_err(|e| e.to_string())?;
    Ok((key, certificate))
}

/// Takes the certificate that has the fingerprint the device is known by, whoever signed it.
#[derive(Debug)]
struct Known(String);

impl ServerCertVerifier for Known {
    fn verify_server_cert(&self, certificate: &CertificateDer, _: &[CertificateDer], _: &ServerName, _: &[u8], _: UnixTime) -> std::result::Result<ServerCertVerified, rustls::Error> {
        if self.0.is_empty() || fingerprint(certificate).eq_ignore_ascii_case(&self.0) { Ok(ServerCertVerified::assertion()) } else { Err(rustls::Error::General("another device answered".into())) }
    }
    fn verify_tls12_signature(&self, message: &[u8], certificate: &CertificateDer, signed: &DigitallySignedStruct) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, certificate, signed, &provider().signature_verification_algorithms)
    }
    fn verify_tls13_signature(&self, message: &[u8], certificate: &CertificateDer, signed: &DigitallySignedStruct) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, certificate, signed, &provider().signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        provider().signature_verification_algorithms.supported_schemes()
    }
}

/// Asks who comes for a certificate. Whoever has none may come, too, but isn't known by it.
#[derive(Debug)]
struct Anyone;

impl ClientCertVerifier for Anyone {
    fn client_auth_mandatory(&self) -> bool {
        false
    }
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }
    fn verify_client_cert(&self, _: &CertificateDer, _: &[CertificateDer], _: UnixTime) -> std::result::Result<ClientCertVerified, rustls::Error> {
        Ok(ClientCertVerified::assertion())
    }
    fn verify_tls12_signature(&self, message: &[u8], certificate: &CertificateDer, signed: &DigitallySignedStruct) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        Known(String::new()).verify_tls12_signature(message, certificate, signed)
    }
    fn verify_tls13_signature(&self, message: &[u8], certificate: &CertificateDer, signed: &DigitallySignedStruct) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        Known(String::new()).verify_tls13_signature(message, certificate, signed)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        Known(String::new()).supported_verify_schemes()
    }
}

// HTTP, as much of it as is needed.

/// The first line, and what is known of the body.
struct Head {
    first: String,
    length: Option<u64>,
    chunked: bool,
}

fn head(from: &mut impl BufRead) -> io::Result<Head> {
    let mut line = || {
        let mut line = String::new();
        from.by_ref().take(16 << 10).read_line(&mut line)?;
        if line.ends_with('\n') { Ok(line.trim_end().to_owned()) } else { Err(io::Error::from(io::ErrorKind::UnexpectedEof)) }
    };
    let mut head = Head { first: line()?, length: None, chunked: false };
    for _ in 0..100 {
        let line = line()?;
        let Some((name, value)) = line.split_once(':') else { return Ok(head) };
        match &*name.to_ascii_lowercase() {
            "content-length" => head.length = value.trim().parse().ok(),
            "transfer-encoding" => head.chunked = value.to_ascii_lowercase().contains("chunked"),
            _ => {}
        }
    }
    Err(io::Error::other("too many headers"))
}

/// A body whose parts each say how long they are.
struct Chunks<'a, R>(&'a mut R, u64, bool);

impl<R: BufRead> Read for Chunks<'_, R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.1 == 0 && !self.2 {
            let mut size = String::new();
            // The one before ends with a line of its own.
            while size.trim().is_empty() {
                size.clear();
                if self.0.by_ref().take(256).read_line(&mut size)? == 0 {
                    return Err(io::ErrorKind::UnexpectedEof.into());
                }
            }
            self.1 = u64::from_str_radix(size.trim().split(';').next().unwrap_or_default(), 16).map_err(io::Error::other)?;
            self.2 = self.1 == 0;
        }
        let most = (out.len() as u64).min(self.1) as usize;
        let n = self.0.read(&mut out[..most])?;
        if n == 0 && most > 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        self.1 -= n as u64;
        Ok(n)
    }
}

fn body<'a, R: BufRead>(head: &Head, from: &'a mut R) -> Box<dyn Read + 'a> {
    match head.length {
        _ if head.chunked => Box::new(Chunks(from, 0, false)),
        length => Box::new(from.take(length.unwrap_or(0))),
    }
}

/// What a query has under this name.
fn asked(target: &str, name: &str) -> String {
    let query = target.split_once('?').map_or("", |q| q.1);
    url::form_urlencoded::parse(query.as_bytes()).find(|p| p.0 == name).map(|p| p.1.into_owned()).unwrap_or_default()
}

/// Asks a device. An empty fingerprint is one that isn't known yet.
fn ask(own: &(CertificateDer<'static>, Vec<u8>), host: SocketAddr, tls: Option<&str>, path: &str, length: u64, mut send: impl Read, wait: Duration) -> io::Result<(u16, Vec<u8>)> {
    trait Both: Read + Write {}
    impl<T: Read + Write> Both for T {}
    let tcp = TcpStream::connect_timeout(&host, Duration::from_millis(1500))?;
    tcp.set_read_timeout(Some(wait))?;
    tcp.set_write_timeout(Some(STUCK))?;
    let stream: Box<dyn Both> = match tls {
        None => Box::new(tcp),
        Some(known) => {
            let config = ClientConfig::builder_with_provider(Arc::new(provider())).with_safe_default_protocol_versions().map_err(io::Error::other)?
                .dangerous().with_custom_certificate_verifier(Arc::new(Known(known.to_owned())))
                .with_client_auth_cert(vec![own.0.clone()], PrivatePkcs8KeyDer::from(own.1.clone()).into()).map_err(io::Error::other)?;
            Box::new(StreamOwned::new(ClientConnection::new(Arc::new(config), ServerName::IpAddress(host.ip().into())).map_err(io::Error::other)?, tcp))
        }
    };
    let mut stream = BufReader::new(stream);
    let to = stream.get_mut();
    write!(to, "POST {path} HTTP/1.1\r\nHost: {host}\r\nContent-Type: {}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n", if path.contains("/upload?") { "application/octet-stream" } else { "application/json" })?;
    let sent = io::copy(&mut send, to).and_then(|_| to.flush());
    // Who doesn't want it may say so before it has it all.
    let head = head(&mut stream).map_err(|e| sent.err().unwrap_or(e))?;
    let status = head.first.split(' ').nth(1).and_then(|s| s.parse().ok()).ok_or(io::ErrorKind::InvalidData)?;
    let mut answer = Vec::new();
    let _ = body(&head, &mut stream).take(1 << 20).read_to_end(&mut answer);
    Ok((status, answer))
}

impl Shared {
    fn meets(&self, info: Info, host: IpAddr) {
        if info.fingerprint.is_empty() || info.fingerprint == self.me.fingerprint {
            return;
        }
        let mut peers = lock(&self.peers);
        let new = !peers.iter().any(|p| p.info.fingerprint == info.fingerprint);
        peers.retain(|p| p.info.fingerprint != info.fingerprint);
        peers.push(Peer { info, host, seen: Instant::now() });
        drop(peers);
        if new {
            (self.tell)(News::Peers);
        }
    }

    fn announce(&self, asks: bool) {
        let info = Info { announce: Some(asks), ..self.me.clone() };
        if let Some(socket) = &self.socket {
            let _ = socket.send_to(&serde_json::to_vec(&info).unwrap_or_default(), (GROUP, PORT));
        }
    }

    /// Tells a device that this one is there, and hears what it is.
    fn meet(&self, host: IpAddr, port: u16, tls: Option<&str>) -> bool {
        let me = serde_json::to_vec(&self.me).unwrap_or_default();
        let Ok((200, answer)) = ask(&self.own, (host, port).into(), tls, &format!("{PATH}register"), me.len() as u64, &*me, Duration::from_secs(3)) else { return false };
        let Ok(info) = serde_json::from_slice::<Info>(&answer) else { return false };
        // An answer says neither where it is nor how to talk to it.
        self.meets(Info { port, protocol: if tls.is_some() { "https" } else { "http" }.into(), ..info }, host);
        true
    }

    /// Hears who comes, and lets them know of this one.
    fn listens(self: Arc<Self>) {
        let Some(socket) = &self.socket else { return };
        let mut bytes = [0; 4096];
        while !self.stop.load(Relaxed) {
            let Ok((n, from)) = socket.recv_from(&mut bytes) else { continue };
            let Ok(info) = serde_json::from_slice::<Info>(&bytes[..n]) else { continue };
            if info.fingerprint == self.me.fingerprint {
                continue;
            }
            let (asks, port) = (info.announce == Some(true), info.port);
            let tls = (info.protocol == "https").then(|| info.fingerprint.clone());
            self.meets(info, from.ip());
            if asks && self.seen.load(Relaxed) {
                let own = Arc::clone(&self);
                thread::spawn(move || if !own.meet(from.ip(), port, tls.as_deref()) { own.announce(false) });
            }
        }
    }

    fn serve(self: Arc<Self>, listener: TcpListener) {
        for tcp in listener.incoming() {
            if self.stop.load(Relaxed) {
                return;
            }
            let Ok(tcp) = tcp else { continue };
            let own = Arc::clone(&self);
            thread::spawn(move || {
                let _ = own.receives(tcp);
            });
        }
    }

    fn receives(&self, tcp: TcpStream) -> io::Result<()> {
        let host = tcp.peer_addr()?.ip();
        tcp.set_read_timeout(Some(STUCK))?;
        tcp.set_write_timeout(Some(STUCK))?;
        let mut stream = BufReader::new(StreamOwned::new(ServerConnection::new(self.server.clone()).map_err(io::Error::other)?, tcp));
        let head = head(&mut stream)?;
        let mut first = head.first.split(' ');
        let (method, target) = (first.next().unwrap_or_default(), first.next().unwrap_or_default());
        let what = target.split('?').next().unwrap_or_default().strip_prefix(PATH).unwrap_or_default();
        let by = stream.get_ref().conn.peer_certificates().and_then(|c| c.first()).map(|c| fingerprint(c));
        let (status, answer) = {
            let mut body = body(&head, &mut stream);
            let mut said = || -> io::Result<Value> {
                let mut said = Vec::new();
                body.by_ref().take(16 << 20).read_to_end(&mut said)?;
                Ok(serde_json::from_slice(&said).unwrap_or_default())
            };
            match (method, what) {
                ("GET", "info") => (200, serde_json::to_value(&self.me).unwrap_or_default()),
                ("POST", "register") => {
                    if let Ok(info) = serde_json::from_value::<Info>(said()?) {
                        self.meets(info, host);
                    }
                    (200, serde_json::to_value(&self.me).unwrap_or_default())
                }
                ("POST", "prepare-upload") => self.is_asked(said()?, host, by),
                ("POST", "upload") => (self.takes(target, host, body), Value::Null),
                ("POST", "cancel") => {
                    let session = asked(target, "sessionId");
                    let mut now = lock(&self.session);
                    if let Some(s) = now.as_mut().filter(|s| s.host == host && (session.is_empty() || s.id == session)) {
                        // One that waits for an answer gets none.
                        match s.answer.take() {
                            Some(_) => *now = None,
                            None => s.ended = true,
                        }
                        drop(now);
                        self.ends();
                    }
                    (200, Value::Null)
                }
                _ => (404, Value::Null),
            }
        };
        let answer = if answer.is_null() { String::new() } else { answer.to_string() };
        let to = stream.get_mut();
        write!(to, "HTTP/1.1 {status} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}", if status == 200 { "OK" } else { "-" }, answer.len())?;
        to.conn.send_close_notify();
        to.flush()
    }

    /// Asks the reader whether they want these.
    fn is_asked(&self, said: Value, host: IpAddr, by: Option<String>) -> (u16, Value) {
        let Some(offers) = said["files"].as_object() else { return (400, Value::Null) };
        let books: Vec<Offer> = offers.iter().filter_map(|(id, f)| Some(Offer { id: id.clone(), ..serde_json::from_value(f.clone()).ok()? })).filter(|o| formats::can_open(Path::new(&o.file_name))).collect();
        if books.is_empty() {
            return (403, Value::Null);
        }
        let (id, (yes, answer)) = (uuid::Uuid::new_v4().to_string(), mpsc::channel());
        {
            let mut now = lock(&self.session);
            if now.is_some() || !self.seen.load(Relaxed) {
                return (409, Value::Null);
            }
            let files = books.iter().map(|b| (b.id.clone(), (b.clone(), uuid::Uuid::new_v4().to_string(), false))).collect();
            *now = Some(Session { id: id.clone(), host, answer: Some(yes), files, got: Vec::new(), done: 0, failed: 0, ended: false });
        }
        let text = |key: &str| said["info"][key].as_str().map(|t| t.chars().take(80).collect::<String>());
        (self.tell)(News::Asks { session: id.clone(), from: text("alias").unwrap_or_default(), model: text("deviceModel"), by, books });
        let yes = answer.recv_timeout(PATIENCE);
        let mut now = lock(&self.session);
        match (now.as_mut().filter(|s| s.id == id), yes) {
            (Some(s), Ok(true)) => {
                let tokens: HashMap<_, _> = s.files.iter().map(|(id, f)| (id.clone(), f.1.clone())).collect();
                (200, json!({ "sessionId": id, "files": tokens }))
            }
            (ours, yes) => {
                if ours.is_some() {
                    *now = None;
                }
                drop(now);
                if yes.is_err() {
                    (self.tell)(News::Withdrawn);
                }
                (403, Value::Null)
            }
        }
    }

    /// Takes a file that was said yes to.
    fn takes(&self, target: &str, host: IpAddr, mut body: impl Read) -> u16 {
        let (session, file, token) = (asked(target, "sessionId"), asked(target, "fileId"), asked(target, "token"));
        let (offer, all) = {
            let now = lock(&self.session);
            let Some(s) = now.as_ref().filter(|s| s.id == session && s.host == host && s.answer.is_none() && !s.ended) else { return 403 };
            let Some((offer, _, false)) = s.files.get(&file).filter(|f| f.1 == token) else { return 403 };
            (offer.clone(), s.files.values().map(|f| f.0.size).sum())
        };
        let mut write = || -> io::Result<PathBuf> {
            let (name, end) = offer.file_name.rsplit_once('.').unwrap_or((&offer.file_name, ""));
            let safe = |part: &str| crate::folders::safe(part).unwrap_or("Book".into());
            let path = crate::folders::written(&format!("{}.{}", safe(name), safe(end)), &[])?;
            let (mut to, mut bytes, mut size, mut told) = (fs::File::create(&path)?, vec![0; 64 << 10], 0, Instant::now());
            loop {
                let n = body.read(&mut bytes)?;
                if n == 0 {
                    break;
                }
                to.write_all(&bytes[..n])?;
                size += n as u64;
                // No more than was said.
                if size > offer.size.max(1 << 20) || self.stop.load(Relaxed) {
                    return Err(io::Error::other("more than was offered"));
                }
                let done = {
                    let mut now = lock(&self.session);
                    let s = now.as_mut().filter(|s| !s.ended).ok_or_else(|| io::Error::other("cancelled"))?;
                    s.done += n as u64;
                    s.done
                };
                if told.elapsed() > Duration::from_millis(100) {
                    told = Instant::now();
                    (self.tell)(News::Comes { done, all });
                }
            }
            if size == offer.size { Ok(path) } else { Err(io::ErrorKind::UnexpectedEof.into()) }
        };
        let written = write();
        {
            let mut now = lock(&self.session);
            let Some(s) = now.as_mut().filter(|s| s.id == session) else { return 409 };
            s.files.entry(file).and_modify(|f| f.2 = true);
            match &written {
                Ok(path) => s.got.push(path.clone()),
                Err(_) => s.failed += 1,
            }
            s.ended |= s.files.values().all(|f| f.2);
        }
        self.ends();
        if written.is_ok() { 200 } else { 500 }
    }

    /// Hands over what came, once nothing more does.
    fn ends(&self) {
        let mut now = lock(&self.session);
        let news = match &*now {
            None => News::Withdrawn,
            Some(s) if !s.ended => return,
            Some(s) => News::Got { files: s.got.clone(), failed: s.files.len() - s.got.len() },
        };
        *now = None;
        drop(now);
        (self.tell)(news);
    }

    fn sends(&self, to: &Peer, files: &[PathBuf]) -> std::result::Result<usize, String> {
        let host = SocketAddr::from((to.host, to.info.port));
        let tls = (to.info.protocol == "https").then_some(&*to.info.fingerprint);
        let sizes: Vec<u64> = files.iter().map(|f| fs::metadata(f).map(|m| m.len()).map_err(|e| e.to_string())).collect::<std::result::Result<_, _>>()?;
        let all: u64 = sizes.iter().sum();
        let offers: serde_json::Map<String, Value> = files.iter().zip(&sizes).enumerate().map(|(i, (f, size))| {
            let kind = match f.extension().and_then(|e| e.to_str()) { Some("epub") => "application/epub+zip", Some("pdf") => "application/pdf", Some("txt") => "text/plain", _ => "application/octet-stream" };
            (i.to_string(), json!({ "id": i.to_string(), "fileName": f.file_name().unwrap_or_default().to_string_lossy(), "size": size, "fileType": kind }))
        }).collect();
        let offer = json!({ "info": self.me, "files": offers }).to_string();
        let gone = |e: io::Error| format!("Can't reach {} ({e})", to.info.alias);
        let (status, answer) = ask(&self.own, host, tls, &format!("{PATH}prepare-upload"), offer.len() as u64, offer.as_bytes(), PATIENCE + STUCK).map_err(gone)?;
        match status {
            200 => {}
            204 => return Ok(0),
            401 => return Err("The device asks for a PIN, which isn't supported.".into()),
            403 => return Err("Declined".into()),
            409 => return Err("The device is busy".into()),
            _ => return Err(format!("The device answered {status}")),
        }
        let answer: Value = serde_json::from_slice(&answer).map_err(|e| e.to_string())?;
        let session = answer["sessionId"].as_str().unwrap_or_default();
        let (mut before, mut sent) = (0, 0);
        for (i, (file, size)) in files.iter().zip(sizes).enumerate() {
            // One without a token isn't wanted.
            let Some(token) = answer["files"][i.to_string()].as_str() else { continue };
            let from = Counts { file: fs::File::open(file).map_err(|e| e.to_string())?.take(size), of: self, done: before, all, told: Instant::now() };
            let path = format!("{PATH}upload?sessionId={}&fileId={i}&token={}", encode(session), encode(token));
            let put = ask(&self.own, host, tls, &path, size, from, PATIENCE);
            if self.cancel.load(Relaxed) {
                let _ = ask(&self.own, host, tls, &format!("{PATH}cancel?sessionId={}", encode(session)), 0, io::empty(), Duration::from_secs(3));
                return Err("Cancelled".into());
            }
            match put.map_err(gone)?.0 {
                200 | 204 => sent += 1,
                status => return Err(format!("The device answered {status}")),
            }
            before += size;
        }
        Ok(sent)
    }
}

/// A file on its way, which tells how much of it is gone.
struct Counts<'a> {
    file: io::Take<fs::File>,
    of: &'a Shared,
    done: u64,
    all: u64,
    told: Instant,
}

impl Read for Counts<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.of.cancel.load(Relaxed) {
            return Err(io::Error::other("cancelled"));
        }
        let n = self.file.read(out)?;
        self.done += n as u64;
        if self.told.elapsed() > Duration::from_millis(100) || n == 0 {
            self.told = Instant::now();
            (self.of.tell)(News::Goes { done: self.done, all: self.all });
        }
        Ok(n)
    }
}

/// The address others find this device at.
pub fn address() -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    // Nothing is sent by that; it only tells which way it would go.
    socket.connect("192.0.2.1:9").ok()?;
    if let IpAddr::V4(ip) = socket.local_addr().ok()?.ip() { Some(ip).filter(|ip| !ip.is_loopback() && !ip.is_unspecified()) } else { None }
}

fn multicast(at: Ipv4Addr) -> io::Result<UdpSocket> {
    use socket2::{Domain, Protocol, Socket, Type};
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    // LocalSend itself may be there, too.
    socket.set_reuse_address(true)?;
    #[cfg(unix)]
    socket.set_reuse_port(true)?;
    socket.bind(&SocketAddr::from(([0, 0, 0, 0], PORT)).into())?;
    socket.join_multicast_v4(&GROUP, &at)?;
    socket.set_multicast_if_v4(&at)?;
    let socket = UdpSocket::from(socket);
    socket.set_read_timeout(Some(Duration::from_secs(2)))?;
    Ok(socket)
}

impl Nearby {
    /// Lets others see this device under a name, from the folder where it is remembered who it is.
    pub fn new(folder: &Path, alias: &str, tell: impl Fn(News) + Send + Sync + 'static) -> Result<Self> {
        Self::at(folder, alias, PORT, address(), tell)
    }

    fn at(folder: &Path, alias: &str, port: u16, network: Option<Ipv4Addr>, tell: impl Fn(News) + Send + Sync + 'static) -> Result<Self> {
        let (key, certificate) = identity(&folder.join("nearby.json"))?;
        let fingerprint = fingerprint(&certificate);
        let own = (CertificateDer::from(certificate), key);
        let server = ServerConfig::builder_with_provider(Arc::new(provider())).with_safe_default_protocol_versions().map_err(|e| e.to_string())?
            .with_client_cert_verifier(Arc::new(Anyone)).with_single_cert(vec![own.0.clone()], PrivatePkcs8KeyDer::from(own.1.clone()).into()).map_err(|e| e.to_string())?;
        // Where another app has the port, any will do: it is told with the name.
        let listener = TcpListener::bind(("0.0.0.0", port)).or_else(|_| TcpListener::bind("0.0.0.0:0")).map_err(|e| e.to_string())?;
        let model = if cfg!(target_os = "android") { "Android" } else if cfg!(target_os = "ios") { "iOS" } else if cfg!(target_os = "macos") { "macOS" } else if cfg!(windows) { "Windows" } else { "Linux" };
        let me = Info {
            alias: alias.into(), version: "2.0".into(), device_model: Some(model.into()), device_type: Some(if cfg!(any(target_os = "android", target_os = "ios")) { "mobile" } else { "desktop" }.into()),
            fingerprint, port: listener.local_addr().map_err(|e| e.to_string())?.port(), protocol: "https".into(), download: false, announce: None,
        };
        let shared = Arc::new(Shared {
            me, own, server: Arc::new(server), peers: Mutex::default(), session: Mutex::default(), socket: network.and_then(|at| multicast(at).ok()),
            stop: AtomicBool::new(false), seen: AtomicBool::new(true), cancel: AtomicBool::new(false), tell: Box::new(tell),
        });
        let (hears, serves) = (Arc::clone(&shared), Arc::clone(&shared));
        thread::spawn(move || hears.listens());
        thread::spawn(move || serves.serve(listener));
        shared.announce(true);
        Ok(Self(shared))
    }

    pub fn me(&self) -> &Info {
        &self.0.me
    }

    /// Whether others see this device: only while its app is in front.
    pub fn show(&self, seen: bool) {
        if !self.0.seen.swap(seen, Relaxed) && seen {
            self.0.announce(true);
        }
    }

    /// Asks who is there, for who chooses one: every second and a half. `scans`: each address of the network by itself, for where
    /// multicast doesn't get through.
    pub fn look(&self, scans: bool) {
        self.0.announce(true);
        let Some(own) = address().filter(|_| scans) else { return };
        let [a, b, c, d] = own.octets();
        let next = Arc::new(Mutex::new((1..255u8).filter(move |&n| n != d)));
        for _ in 0..32 {
            let (next, shared) = (Arc::clone(&next), Arc::clone(&self.0));
            thread::spawn(move || loop {
                let Some(n) = lock(&next).next().filter(|_| !shared.stop.load(Relaxed)) else { return };
                shared.meet([a, b, c, n].into(), PORT, Some(""));
            });
        }
    }

    pub fn peers(&self) -> Vec<Peer> {
        let mut peers = lock(&self.0.peers);
        peers.retain(|p| p.seen.elapsed() < PRESENT);
        let mut all = peers.clone();
        all.sort_by(|a, b| a.info.alias.cmp(&b.info.alias).then_with(|| a.info.fingerprint.cmp(&b.info.fingerprint)));
        all
    }

    /// Whether the reader wants what [`News::Asks`] told of.
    pub fn answer(&self, session: &str, yes: bool) {
        if let Some(to) = lock(&self.0.session).as_mut().filter(|s| s.id == session).and_then(|s| s.answer.take()) {
            let _ = to.send(yes);
        }
    }

    pub fn send(&self, to: Peer, files: Vec<PathBuf>) {
        let shared = Arc::clone(&self.0);
        shared.cancel.store(false, Relaxed);
        thread::spawn(move || {
            let sent = shared.sends(&to, &files);
            (shared.tell)(News::Sent(sent));
        });
    }

    /// Stops what is sent.
    pub fn cancel(&self) {
        self.0.cancel.store(true, Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_book_goes_from_one_device_to_another() {
        let dir = std::env::temp_dir().join(format!("readest-nearby-{}", std::process::id()));
        let device = |name: &str| {
            let folder = dir.join(name);
            fs::create_dir_all(&folder).unwrap();
            let (tell, told) = mpsc::channel();
            (Nearby::at(&folder, name, 0, None, move |n| _ = tell.send(n)).unwrap(), told)
        };
        let ((a, a_told), (b, b_told)) = (device("A"), device("B"));
        let file = dir.join("A book: the first.epub");
        fs::write(&file, vec![7; 300_000]).unwrap();
        assert!(a.0.meet([127, 0, 0, 1].into(), b.me().port, Some("")));
        let (to, back) = (a.peers().remove(0), b.peers().remove(0));
        assert_eq!((&*to.info.alias, &to.info.fingerprint, &*back.info.alias), ("B", &b.me().fingerprint, "A"));
        let until = |told: &mpsc::Receiver<News>, want: fn(&News) -> bool| loop {
            let news = told.recv_timeout(Duration::from_secs(10)).expect("something is told");
            if want(&news) { return news }
        };
        // What isn't a book is not even asked about.
        a.send(to.clone(), vec![file.clone(), dir.join("A/nearby.json")]);
        let News::Asks { session, from, by, books, .. } = until(&b_told, |n| matches!(n, News::Asks { .. })) else { unreachable!() };
        assert_eq!((&*from, books.len(), books[0].size, by.as_ref()), ("A", 1, 300_000, Some(&a.me().fingerprint)));
        b.answer(&session, true);
        let News::Got { files, failed: 0 } = until(&b_told, |n| matches!(n, News::Got { .. })) else { panic!("it came") };
        assert_eq!((fs::read(&files[0]).unwrap().len(), files[0].file_name().unwrap().to_str()), (300_000, Some("A book - the first.epub")));
        assert_eq!(until(&a_told, |n| matches!(n, News::Sent(_))), News::Sent(Ok(1)));
        // Nor is anything taken without a yes, or by who has another certificate.
        a.send(to.clone(), vec![file.clone()]);
        let News::Asks { session, .. } = until(&b_told, |n| matches!(n, News::Asks { .. })) else { unreachable!() };
        b.answer(&session, false);
        assert_eq!(until(&a_told, |n| matches!(n, News::Sent(_))), News::Sent(Err("Declined".into())));
        a.send(Peer { info: Info { fingerprint: a.me().fingerprint.clone(), ..to.info }, ..to }, vec![file]);
        assert!(matches!(until(&a_told, |n| matches!(n, News::Sent(_))), News::Sent(Err(_))));
        // The next time it is the same device.
        let known = b.me().fingerprint.clone();
        drop(b);
        assert_eq!(Nearby::at(&dir.join("B"), "B", 0, None, |_| {}).unwrap().me().fingerprint, known);
        drop(a);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_body_may_come_in_pieces() {
        let mut from = io::BufReader::new(&b"POST /x HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nab\r\n\r\n3;x=y\r\ncde\r\n0\r\n\r\n"[..]);
        let head = head(&mut from).unwrap();
        let mut all = String::new();
        body(&head, &mut from).read_to_string(&mut all).unwrap();
        assert_eq!((&*head.first, &*all), ("POST /x HTTP/1.1", "ab\r\ncde"));
        assert_eq!(asked("/a?fileId=a%20b&token=c", "fileId"), "a b");
    }
}
