// Riot Account Quickswap's local appear-offline protocol is adapted from Deceive.
// Copyright (C) 2018-2024 molenzwiebel and contributors.
// Copyright (C) 2026 RiotAccountQuickswap contributors. SPDX-License-Identifier: GPL-3.0-only

use crate::store::invalid;
use quick_xml::{Reader, Writer, events::Event};
use reqwest::{Client, Url, redirect::Policy};
use serde_json::{Value, json};
use std::{
    fmt::Write as _,
    io,
    net::{Ipv4Addr, TcpListener},
    sync::{Arc, Mutex, RwLock, mpsc},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    net::{TcpListener as AsyncListener, TcpStream},
    sync::{Semaphore, oneshot},
    time::timeout,
};
use tokio_rustls::{
    TlsAcceptor,
    rustls::{ServerConfig, pki_types::PrivatePkcs8KeyDer},
};

const ADDRESS: Ipv4Addr = Ipv4Addr::LOCALHOST;
const CHAT_HOST: &str = "127.0.0.1";
const ORIGIN: &str = "https://clientconfig.rpg.riotgames.com";
const DEFAULT_UPSTREAM: &str = "br.chat.si.riotgames.com";
const DEFAULT_PORT: u16 = 5223;
const DEADLINE: Duration = Duration::from_secs(15);
const AUTHORIZED_WINDOW: Duration = Duration::from_secs(3600);
const MAX_CONFIG: usize = 4 * 1024 * 1024;
const MAX_XML: usize = 2 * 1024 * 1024;

type Upstream = Arc<RwLock<(String, u16)>>;

pub struct Proxy {
    port: u16,
    token: String,
    stop: Option<oneshot::Sender<()>>,
    worker: Option<JoinHandle<()>>,
}

impl Proxy {
    pub fn start() -> io::Result<Self> {
        let config = listener()?;
        let chat = listener()?;
        let port = config.local_addr()?.port();
        // Bearer secret in the config URL; without it any local process could relay via this listener.
        let mut token_bytes = [0u8; 16];
        getrandom::fill(&mut token_bytes).map_err(io::Error::other)?;
        let mut token = String::with_capacity(32);
        for byte in token_bytes {
            let _ = write!(token, "{byte:02x}");
        }

        let worker_token = token.clone();
        let authorized = Arc::new(Mutex::new(None));
        let (stop, stopped) = oneshot::channel();
        let (ready, result) = mpsc::sync_channel(1);
        let worker = thread::Builder::new()
            .name("riot-presence".into())
            .spawn(move || {
                let startup = || {
                    let runtime = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()?;
                    let acceptor = local_tls()?;
                    let connector = native_tls::TlsConnector::new()
                        .map_err(io::Error::other)?
                        .into();
                    let http = Client::builder()
                        .no_proxy()
                        .redirect(Policy::none())
                        .timeout(DEADLINE)
                        .build()
                        .map_err(io::Error::other)?;
                    Ok::<_, io::Error>((runtime, acceptor, connector, http))
                };
                let (runtime, acceptor, connector, http) = match startup() {
                    Ok(parts) => parts,
                    Err(error) => {
                        let _ = ready.send(Err(error));
                        return;
                    }
                };
                runtime.block_on(async move {
                    let (config, chat) = match (
                        AsyncListener::from_std(config),
                        AsyncListener::from_std(chat),
                    ) {
                        (Ok(config), Ok(chat)) => (config, chat),
                        (Err(error), _) | (_, Err(error)) => {
                            let _ = ready.send(Err(error));
                            return;
                        }
                    };
                    if ready.send(Ok(())).is_ok() {
                        serve(
                            config,
                            chat,
                            acceptor,
                            connector,
                            http,
                            worker_token,
                            authorized,
                            stopped,
                        )
                        .await;
                    }
                });
            })?;
        match result.recv_timeout(DEADLINE) {
            Ok(Ok(())) => {}
            Ok(Err(error)) => return Err(error),
            Err(_) => {
                return Err(invalid("The presence worker did not start in time."));
            }
        }
        Ok(Self {
            port,
            token,
            stop: Some(stop),
            worker: Some(worker),
        })
    }

    pub fn launch_arg(&self) -> String {
        format!(
            "--client-config-url=http://{ADDRESS}:{}/{}",
            self.port, self.token
        )
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn listener() -> io::Result<TcpListener> {
    let listener = TcpListener::bind((ADDRESS, 0))?;
    listener.set_nonblocking(true)?;
    Ok(listener)
}

fn local_tls() -> io::Result<TlsAcceptor> {
    let rcgen::CertifiedKey { cert, signing_key } =
        rcgen::generate_simple_self_signed(vec![CHAT_HOST.into(), "localhost".into()])
            .map_err(io::Error::other)?;
    let key = PrivatePkcs8KeyDer::from(signing_key.serialize_der()).into();
    let config = ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(vec![cert.der().clone()], key)
        .map_err(io::Error::other)?;
    Ok(TlsAcceptor::from(Arc::new(config)))
}

#[expect(
    clippy::too_many_arguments,
    reason = "startup-only collaborator bundle, built once"
)]
async fn serve(
    config: AsyncListener,
    chat: AsyncListener,
    acceptor: TlsAcceptor,
    connector: tokio_native_tls::TlsConnector,
    http: Client,
    token: String,
    authorized: Arc<Mutex<Option<Instant>>>,
    mut stopped: oneshot::Receiver<()>,
) {
    let Ok(port) = chat.local_addr().map(|address| address.port()) else {
        return;
    };
    let upstream = Arc::new(RwLock::new((DEFAULT_UPSTREAM.into(), DEFAULT_PORT)));
    let config_slots = Arc::new(Semaphore::new(8));
    let chat_slots = Arc::new(Semaphore::new(4));
    loop {
        tokio::select! {
            _ = &mut stopped => return,
            connection = config.accept() => {
                // A failed accept (e.g. EMFILE) must not kill the proxy.
                let Ok((mut stream, _)) = connection else { continue };
                let Ok(slot) = config_slots.clone().try_acquire_owned() else { continue };
                let upstream = upstream.clone();
                let client = http.clone();
                let token = token.clone();
                let authorized = authorized.clone();
                tokio::spawn(async move {
                    let _slot = slot;
                    let request = config_request(&mut stream, &client, upstream, port, &token, &authorized);
                    match timeout(DEADLINE, request).await {
                        Ok(Ok(())) => {}
                        _ => { let _ = timeout(Duration::from_secs(1), respond(&mut stream, 502, b"Unavailable")).await; }
                    }
                });
            }
            connection = chat.accept() => {
                let Ok((stream, _)) = connection else { continue };
                // Chat relay opens only within AUTHORIZED_WINDOW of a successful authorized fetch.
                let authorized_at = authorized.lock().ok().and_then(|guard| *guard);
                if authorized_at.is_none_or(|at| at.elapsed() >= AUTHORIZED_WINDOW) {
                    continue;
                }
                let Ok(slot) = chat_slots.clone().try_acquire_owned() else { continue };
                let Ok(target) = upstream.read().map(|value| value.clone()) else { continue };
                let acceptor = acceptor.clone();
                let connector = connector.clone();
                tokio::spawn(async move {
                    let _slot = slot;
                    let _ = relay(stream, target, acceptor, connector).await;
                });
            }
        }
    }
}

async fn read_request_head(stream: &mut TcpStream) -> io::Result<Vec<u8>> {
    let mut request_bytes = Vec::new();
    let mut buffer = [0; 2048];
    loop {
        let read = stream.read(&mut buffer).await?;
        if read == 0 {
            return Err(invalid("Incomplete presence configuration request."));
        }
        request_bytes.extend_from_slice(&buffer[..read]);
        if request_bytes.len() > 16 * 1024 {
            return Err(invalid("Presence configuration request is too large."));
        }
        if request_bytes.windows(4).any(|window| window == b"\r\n\r\n") {
            return Ok(request_bytes);
        }
    }
}

async fn config_request(
    stream: &mut TcpStream,
    client: &Client,
    upstream: Upstream,
    port: u16,
    token: &str,
    authorized: &Mutex<Option<Instant>>,
) -> io::Result<()> {
    let request_bytes = read_request_head(stream).await?;
    let mut headers = [httparse::EMPTY_HEADER; 64];
    let mut request = httparse::Request::new(&mut headers);
    let status = request.parse(&request_bytes).map_err(io::Error::other)?;
    let prefix = format!("/{token}/");
    let Some(path) = request.path.filter(|path| {
        status.is_complete()
            && request.method == Some("GET")
            && path.starts_with(&prefix)
            && !path[prefix.len()..].starts_with('/')
    }) else {
        return respond(stream, 404, b"Not found").await;
    };
    let path = &path[prefix.len() - 1..];
    let url = Url::parse(&format!("{ORIGIN}{path}")).map_err(io::Error::other)?;
    if url.host_str() != Some("clientconfig.rpg.riotgames.com") || url.scheme() != "https" {
        return respond(stream, 400, b"Bad request").await;
    }
    let mut outbound = client.get(url);
    for header in request.headers.iter() {
        let name = header.name.to_ascii_lowercase();
        if matches!(
            name.as_str(),
            "accept" | "authorization" | "user-agent" | "cookie"
        ) || name.starts_with("x-riot-")
        {
            outbound = outbound.header(header.name, header.value);
        }
    }
    let mut response = outbound.send().await.map_err(io::Error::other)?;
    let status = response.status();
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(io::Error::other)? {
        if chunk.len() > MAX_CONFIG.saturating_sub(body.len()) {
            return Err(invalid("Riot configuration response is too large."));
        }
        body.extend_from_slice(&chunk);
    }
    let body = if status.is_success() {
        let rewritten = rewritten_config(&body, &upstream, port)?;
        // Authorize chat only after a successful rewrite; non-2xx passthrough must not open the relay.
        if let Ok(mut authorized_at) = authorized.lock() {
            *authorized_at = Some(Instant::now());
        }
        rewritten
    } else {
        body
    };
    respond(stream, status.as_u16(), &body).await
}

fn rewritten_config(body: &[u8], upstream: &Upstream, port: u16) -> io::Result<Vec<u8>> {
    let Ok(mut config) = serde_json::from_slice::<Value>(body) else {
        return Ok(body.to_vec());
    };
    let Some(config) = config.as_object_mut() else {
        return Ok(body.to_vec());
    };
    if !(config.contains_key("chat.host") || config.contains_key("chat.affinities")) {
        return Ok(body.to_vec());
    }
    let host = config
        .get("chat.host")
        .and_then(Value::as_str)
        .or_else(|| {
            config
                .get("chat.affinities")
                .and_then(Value::as_object)
                .and_then(|affinities| affinities.values().find_map(Value::as_str))
        })
        .filter(|host| {
            host.ends_with(".riotgames.com")
                && host
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-'))
        })
        .ok_or_else(|| invalid("The Riot configuration contained an unexpected chat address."))?;
    let upstream_port = config
        .get("chat.port")
        .and_then(Value::as_u64)
        .and_then(|value| u16::try_from(value).ok())
        .filter(|value| *value > 0)
        .unwrap_or(DEFAULT_PORT);
    *upstream
        .write()
        .map_err(|_| invalid("Could not update the chat address."))? = (host.into(), upstream_port);
    config.insert("chat.host".into(), json!(CHAT_HOST));
    config.insert("chat.port".into(), json!(port));
    // Client must accept the local cert; exposure is bounded by the token gate and AUTHORIZED_WINDOW in serve().
    config.insert("chat.allow_bad_cert.enabled".into(), json!(true));
    config.insert("chat.use_tls.enabled".into(), json!(true));
    if let Some(affinities) = config
        .get_mut("chat.affinities")
        .and_then(Value::as_object_mut)
    {
        for affinity in affinities.values_mut() {
            *affinity = json!(CHAT_HOST);
        }
    }
    Ok(serde_json::to_vec(config)?)
}

async fn respond(stream: &mut TcpStream, status: u16, body: &[u8]) -> io::Result<()> {
    let headers = format!(
        "HTTP/1.1 {status} Riot\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(headers.as_bytes()).await?;
    stream.write_all(body).await?;
    stream.shutdown().await
}

async fn relay(
    local: TcpStream,
    (host, port): (String, u16),
    acceptor: TlsAcceptor,
    connector: tokio_native_tls::TlsConnector,
) -> io::Result<()> {
    let bridge = async {
        let remote = TcpStream::connect((host.as_str(), port)).await?;
        tokio::try_join!(acceptor.accept(local), async {
            connector
                .connect(&host, remote)
                .await
                .map_err(io::Error::other)
        },)
    };
    let (local, remote) = timeout(DEADLINE, bridge).await??;
    let (from_client, mut to_client) = tokio::io::split(local);
    let (mut from_riot, to_riot) = tokio::io::split(remote);
    tokio::select! {
        result = filter(from_client, to_riot) => result,
        result = tokio::io::copy(&mut from_riot, &mut to_client) => result.map(|_| ()),
    }
}

async fn filter(
    input: impl AsyncRead + Unpin,
    mut output: impl AsyncWrite + Unpin,
) -> io::Result<()> {
    let mut reader = Reader::from_reader(BufReader::new(input));
    reader.config_mut().check_end_names = false;
    let mut event_bytes = Vec::new();
    let mut wire = Vec::new();
    let mut suppressed_depth = 0_usize;
    loop {
        let event = reader
            .read_event_into_async(&mut event_bytes)
            .await
            .map_err(io::Error::other)?;
        if event.len() > MAX_XML {
            return Err(invalid("XMPP message is too large."));
        }
        match event {
            Event::Eof => return output.shutdown().await,
            Event::Start(_) if suppressed_depth > 0 => suppressed_depth += 1,
            Event::End(_) if suppressed_depth > 0 => suppressed_depth -= 1,
            _ if suppressed_depth > 0 => {}
            Event::Start(ref tag) | Event::Empty(ref tag)
                if tag.local_name().as_ref() == "presence" =>
            {
                if matches!(event, Event::Start(_)) {
                    suppressed_depth = 1;
                }
                output.write_all(b"<presence type='unavailable'/>").await?;
            }
            other => {
                Writer::new(&mut wire).write_event(other)?;
                output.write_all(&wire).await?;
            }
        }
        output.flush().await?;
        event_bytes.clear();
        wire.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn upstream() -> Upstream {
        Arc::new(RwLock::new((DEFAULT_UPSTREAM.into(), DEFAULT_PORT)))
    }

    #[test]
    fn rewritten_config_valid_host_and_affinities() {
        let upstream = upstream();
        let body = br#"{"chat.host":"br.chat.si.riotgames.com","chat.port":5223,"chat.affinities":{"a":"br.chat.si.riotgames.com","b":"na.chat.si.riotgames.com"}}"#;
        let out = rewritten_config(body, &upstream, 12345).expect("valid config");
        let value: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(value["chat.host"], json!("127.0.0.1"));
        assert_eq!(value["chat.allow_bad_cert.enabled"], json!(true));
        let affinities = value["chat.affinities"].as_object().unwrap();
        assert!(!affinities.is_empty());
        assert!(affinities.values().all(|v| v == &json!("127.0.0.1")));
        assert_eq!(
            *upstream.read().unwrap(),
            ("br.chat.si.riotgames.com".to_string(), 5223)
        );
    }

    #[test]
    fn rewritten_config_evil_host_suffix_is_rejected() {
        let upstream = upstream();
        let body = br#"{"chat.host":"chat.riotgames.com.evil.com"}"#;
        assert!(rewritten_config(body, &upstream, 12345).is_err());
    }

    #[test]
    fn rewritten_config_affinities_only_evil_host_is_rejected() {
        let upstream = upstream();
        let body = br#"{"chat.affinities":{"a":"chat.riotgames.com.evil.com"}}"#;
        assert!(rewritten_config(body, &upstream, 12345).is_err());
    }

    #[test]
    fn rewritten_config_without_chat_keys_is_unchanged() {
        let upstream = upstream();
        let body = br#"{"foo":1}"#;
        let out = rewritten_config(body, &upstream, 12345).unwrap();
        assert_eq!(out, body);
    }

    #[test]
    fn rewritten_config_zero_port_defaults_to_5223() {
        let upstream = upstream();
        let body = br#"{"chat.host":"br.chat.si.riotgames.com","chat.port":0}"#;
        rewritten_config(body, &upstream, 12345).unwrap();
        assert_eq!(upstream.read().unwrap().1, 5223);
    }

    async fn run_filter(input: &str) -> String {
        let (mut input_writer, input_reader) = tokio::io::duplex(8192);
        let (mut output_reader, output_writer) = tokio::io::duplex(8192);
        let task = tokio::spawn(async move { filter(input_reader, output_writer).await });
        input_writer.write_all(input.as_bytes()).await.unwrap();
        input_writer.shutdown().await.unwrap();
        drop(input_writer);
        let mut out = Vec::new();
        output_reader.read_to_end(&mut out).await.unwrap();
        task.await.unwrap().unwrap();
        String::from_utf8(out).unwrap()
    }

    #[tokio::test]
    async fn filter_replaces_presence_with_unavailable_and_passes_siblings() {
        let out =
            run_filter("<presence><show>away</show></presence><message>hello</message>").await;
        assert!(out.contains("<presence"), "{out}");
        assert!(out.contains("unavailable"), "{out}");
        assert!(out.contains("hello"), "{out}");
        assert!(!out.contains("away"), "{out}");
    }

    #[tokio::test]
    async fn filter_replaces_empty_presence() {
        let out = run_filter("<presence/><message>hi</message>").await;
        assert!(out.contains("<presence"), "{out}");
        assert!(out.contains("unavailable"), "{out}");
        assert!(out.contains("hi"), "{out}");
    }

    #[tokio::test]
    async fn filter_suppresses_nested_presence_until_its_end() {
        let out =
            run_filter("<message><presence><show>away</show></presence>world</message>").await;
        assert!(out.contains("<message>"), "{out}");
        assert!(out.contains("unavailable"), "{out}");
        assert!(out.contains("world"), "{out}");
        assert!(out.contains("</message>"), "{out}");
        assert!(!out.contains("away"), "{out}");
        assert!(!out.contains("<show>"), "{out}");
    }
}
