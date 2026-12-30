//! A mail server on this machine: TLS with its own certificate, and nothing is passed on.

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use backend::{config::MailConfig, services::mail::Mailer};
use lettre::transport::smtp::client::Certificate;
use openssl::{
    asn1::Asn1Time,
    bn::BigNum,
    hash::MessageDigest,
    pkey::PKey,
    rsa::Rsa,
    x509::{extension::SubjectAlternativeName, X509NameBuilder, X509},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader},
    net::TcpListener,
};

pub const USER: &str = "sender@example.com";
/// The Base64 of "\0sender@example.com\0app password"
const LOGIN: &str = "AUTH PLAIN AHNlbmRlckBleGFtcGxlLmNvbQBhcHAgcGFzc3dvcmQ=";

#[derive(Clone, Debug)]
pub struct Received {
    pub from: String,
    pub to: String,
    /// As sent, with its headers
    pub raw: String,
}

impl Received {
    /// The plain text and the HTML, decoded
    pub fn bodies(&self) -> [String; 2] {
        let parts: Vec<_> = self.raw.split("Content-Transfer-Encoding: ").collect();
        assert_eq!(parts.len(), 3, "{}", self.raw);
        [parts[1], parts[2]].map(|part| {
            let (encoding, body) = part.split_once("\r\n\r\n").unwrap();
            let body = body.split("\r\n--").next().unwrap();
            match encoding.lines().next().unwrap() {
                "base64" => {
                    let bytes = openssl::base64::decode_block(&body.replace("\r\n", "")).unwrap();
                    String::from_utf8(bytes).unwrap()
                }
                "7bit" => body.to_owned(),
                "quoted-printable" => quoted_printable(body),
                other => panic!("{other} is not expected"),
            }
        })
    }

    pub fn text(&self) -> String {
        self.bodies()[0].clone()
    }

    /// The code that a person reads and types
    pub fn code(&self) -> String {
        let text = self.text();
        let is_code = |line: &&str| line.len() == 6 && line.bytes().all(|b| b.is_ascii_digit());
        text.lines().find(is_code).expect(&text).to_owned()
    }
}

fn quoted_printable(body: &str) -> String {
    // A line that ends with "=" goes on in the next one.
    let joined = body.replace("=\r\n", "");
    let mut bytes = Vec::new();
    let mut rest = joined.as_bytes();
    while let Some((&first, after)) = rest.split_first() {
        rest = after;
        if first == b'=' {
            let (hex, after) = rest.split_at(2);
            bytes.push(u8::from_str_radix(std::str::from_utf8(hex).unwrap(), 16).unwrap());
            rest = after;
        } else {
            bytes.push(first);
        }
    }
    String::from_utf8(bytes).unwrap()
}

#[derive(Default)]
struct State {
    received: Vec<Received>,
    connections: usize,
    /// Answers to the next mails instead of taking them
    refusals: Vec<&'static str>,
    silent: bool,
}

#[derive(Clone)]
pub struct Post {
    state: Arc<Mutex<State>>,
    port: u16,
    pub certificate: Vec<u8>,
    implicit_tls: bool,
}

impl Post {
    pub async fn start() -> Self {
        Self::open(false).await
    }

    /// Without STARTTLS, as on port 465
    pub async fn start_with_tls() -> Self {
        Self::open(true).await
    }

    async fn open(implicit_tls: bool) -> Self {
        let (certificate, key) = new_certificate();
        let identity = native_tls::Identity::from_pkcs8(&certificate, &key).unwrap();
        let acceptor = native_tls::TlsAcceptor::new(identity).unwrap();
        let acceptor = tokio_native_tls::TlsAcceptor::from(acceptor);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let post = Post {
            state: Arc::default(),
            port: listener.local_addr().unwrap().port(),
            certificate,
            implicit_tls,
        };
        let state = post.state.clone();
        tokio::spawn(async move {
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                let (acceptor, state) = (acceptor.clone(), state.clone());
                state.lock().unwrap().connections += 1;
                tokio::spawn(async move {
                    if !implicit_tls && greet_and_start_tls(&mut stream).await.is_none() {
                        return;
                    }
                    if let Ok(stream) = acceptor.accept(stream).await {
                        talk(stream, state, implicit_tls).await;
                    }
                });
            }
        });
        post
    }

    pub fn config(&self) -> MailConfig {
        MailConfig {
            host: "localhost".to_owned(),
            port: self.port,
            implicit_tls: self.implicit_tls,
            user: USER.to_owned(),
            password: "app password".to_owned(),
            from: USER.parse().unwrap(),
            from_name: "오로라".to_owned(),
            daily_limit: 200,
            extra_root: Some(Certificate::from_pem(&self.certificate).unwrap()),
        }
    }

    pub fn mailer(&self) -> Arc<Mailer> {
        Arc::new(Mailer::new(&self.config()).unwrap())
    }

    pub fn received(&self) -> Vec<Received> {
        self.state.lock().unwrap().received.clone()
    }

    pub fn connections(&self) -> usize {
        self.state.lock().unwrap().connections
    }

    /// Waits for mails that are sent after the answer.
    pub async fn wait_for(&self, count: usize) -> Vec<Received> {
        for _ in 0..500 {
            let received = self.received();
            if received.len() >= count {
                assert_eq!(received.len(), count);
                return received;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("{} of {count} mails came", self.received().len());
    }

    pub async fn last_code(&self, count: usize) -> String {
        self.wait_for(count).await.last().unwrap().code()
    }

    pub fn refuse(&self, answers: &[&'static str]) {
        self.state.lock().unwrap().refusals = answers.to_vec();
    }

    /// Takes connections, but never answers a login.
    pub fn be_silent(&self, silent: bool) {
        self.state.lock().unwrap().silent = silent;
    }
}

async fn greet_and_start_tls<S: AsyncRead + AsyncWrite + Unpin>(stream: &mut S) -> Option<()> {
    let mut stream = BufReader::new(stream);
    stream.write_all(b"220 test\r\n").await.ok()?;
    loop {
        let mut line = String::new();
        if stream.read_line(&mut line).await.ok()? == 0 {
            return None;
        }
        let answer: &[u8] = match line.trim_end() {
            "STARTTLS" => {
                stream.write_all(b"220 go\r\n").await.ok()?;
                return Some(());
            }
            hello if hello.starts_with("EHLO") => b"250-test\r\n250 STARTTLS\r\n",
            _ => b"530 TLS first\r\n",
        };
        stream.write_all(answer).await.ok()?;
    }
}

async fn talk<S: AsyncRead + AsyncWrite + Unpin>(
    stream: S,
    state: Arc<Mutex<State>>,
    greet: bool,
) -> Option<()> {
    let mut stream = BufReader::new(stream);
    if greet {
        stream.write_all(b"220 test\r\n").await.ok()?;
    }
    let (mut from, mut to) = (String::new(), String::new());
    loop {
        let mut line = String::new();
        if stream.read_line(&mut line).await.ok()? == 0 {
            return None;
        }
        let line = line.trim_end();
        let answer = if line.starts_with("EHLO") {
            "250-test\r\n250-8BITMIME\r\n250 AUTH PLAIN".to_owned()
        } else if line.starts_with("AUTH") {
            if state.lock().unwrap().silent {
                std::future::pending::<()>().await;
            }
            assert_eq!(line, LOGIN);
            "235 ok".to_owned()
        } else if let Some(address) = line.strip_prefix("MAIL FROM:") {
            address.split_whitespace().next()?.clone_into(&mut from);
            "250 ok".to_owned()
        } else if let Some(address) = line.strip_prefix("RCPT TO:") {
            address.clone_into(&mut to);
            let refusals = &mut state.lock().unwrap().refusals;
            if refusals.is_empty() {
                "250 ok".to_owned()
            } else {
                // Real servers quote the address too.
                format!("{} {to}", refusals.remove(0))
            }
        } else if line == "DATA" {
            stream.write_all(b"354 go\r\n").await.ok()?;
            let mut raw = String::new();
            while !raw.ends_with("\r\n.\r\n") {
                if stream.read_line(&mut raw).await.ok()? == 0 {
                    return None;
                }
            }
            state.lock().unwrap().received.push(Received {
                from: from.clone(),
                to: to.trim_matches(['<', '>']).to_owned(),
                raw,
            });
            "250 ok".to_owned()
        } else if line == "QUIT" {
            stream.write_all(b"221 bye\r\n").await.ok()?;
            return None;
        } else {
            "250 ok".to_owned()
        };
        stream
            .write_all(format!("{answer}\r\n").as_bytes())
            .await
            .ok()?;
    }
}

/// For localhost, as PEM, with its key
fn new_certificate() -> (Vec<u8>, Vec<u8>) {
    let key = PKey::from_rsa(Rsa::generate(2048).unwrap()).unwrap();
    let mut name = X509NameBuilder::new().unwrap();
    name.append_entry_by_text("CN", "localhost").unwrap();
    let name = name.build();
    let mut builder = X509::builder().unwrap();
    builder.set_version(2).unwrap();
    let serial = BigNum::from_u32(1).unwrap().to_asn1_integer().unwrap();
    builder.set_serial_number(&serial).unwrap();
    builder.set_subject_name(&name).unwrap();
    builder.set_issuer_name(&name).unwrap();
    builder.set_pubkey(&key).unwrap();
    builder
        .set_not_before(&Asn1Time::days_from_now(0).unwrap())
        .unwrap();
    builder
        .set_not_after(&Asn1Time::days_from_now(2).unwrap())
        .unwrap();
    let names = SubjectAlternativeName::new()
        .dns("localhost")
        .build(&builder.x509v3_context(None, None))
        .unwrap();
    builder.append_extension(names).unwrap();
    builder.sign(&key, MessageDigest::sha256()).unwrap();
    (
        builder.build().to_pem().unwrap(),
        key.private_key_to_pem_pkcs8().unwrap(),
    )
}
