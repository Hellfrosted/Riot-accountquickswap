// Riot Switcher's local appear-offline protocol is adapted from Deceive.
// Copyright (C) 2018-2024 molenzwiebel and contributors.
// Copyright (C) 2026 RiotSwitcher contributors. SPDX-License-Identifier: GPL-3.0-only

use quick_xml::{Reader, Writer, events::Event};
use reqwest::{Client, Url, redirect::Policy};
use serde_json::{Value, json};
use std::{
    io::{self, ErrorKind},
    net::{Ipv4Addr, TcpListener},
    sync::{
        Arc, RwLock,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::Duration,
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
        // Per-launch bearer secret embedded in the config URL handed to the
        // Riot client. Without it, any local process could use this loopback
        // listener as an unauthenticated relay with the user's IP and headers.
        let mut token_bytes = [0u8; 16];
        getrandom::fill(&mut token_bytes).map_err(io::Error::other)?;
        let token = token_bytes
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();

        let worker_token = token.clone();
        let authorized = Arc::new(AtomicBool::new(false));
        let worker_authorized = authorized.clone();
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
                            worker_authorized,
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

#[allow(clippy::too_many_arguments)]
async fn serve(
    config: AsyncListener,
    chat: AsyncListener,
    acceptor: TlsAcceptor,
    connector: tokio_native_tls::TlsConnector,
    http: Client,
    token: String,
    authorized: Arc<AtomicBool>,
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
                // One failed accept (e.g. EMFILE) must not kill the proxy the
                // just-launched client is pointing at.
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
                // XMPP has no URL to carry the launch token, so the chat relay
                // only opens after a token-authorized config fetch in this run.
                if !authorized.load(Ordering::Relaxed) {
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

async fn config_request(
    stream: &mut TcpStream,
    client: &Client,
    upstream: Upstream,
    port: u16,
    token: &str,
    authorized: &AtomicBool,
) -> io::Result<()> {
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
            break;
        }
    }
    let mut headers = [httparse::EMPTY_HEADER; 64];
    let mut request = httparse::Request::new(&mut headers);
    let status = request.parse(&request_bytes).map_err(io::Error::other)?;
    // The launch token is the first path segment the client was configured
    // with; strip it before resolving the real Riot configuration path.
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
    authorized.store(true, Ordering::Relaxed);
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
    if status.is_success()
        && let Ok(mut config) = serde_json::from_slice::<Value>(&body)
        && let Some(config) = config.as_object_mut()
        && (config.contains_key("chat.host") || config.contains_key("chat.affinities"))
    {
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
            .ok_or_else(|| {
                invalid("The Riot configuration contained an unexpected chat address.")
            })?;
        let upstream_port = config
            .get("chat.port")
            .and_then(Value::as_u64)
            .and_then(|value| u16::try_from(value).ok())
            .filter(|value| *value > 0)
            .unwrap_or(DEFAULT_PORT);
        *upstream
            .write()
            .map_err(|_| invalid("Could not update the chat address."))? =
            (host.into(), upstream_port);
        config.insert("chat.host".into(), json!(CHAT_HOST));
        config.insert("chat.port".into(), json!(port));
        // The client must accept this proxy's locally minted certificate or
        // the chat relay cannot function; exposure is bounded because the
        // relay only opens after a token-authorized config fetch (serve()).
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
        body = serde_json::to_vec(config)?;
    }
    respond(stream, status.as_u16(), &body).await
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
                if tag.local_name().as_ref() == b"presence" =>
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

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, message)
}
