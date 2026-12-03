use crate::{preferences, session, store::Store};
use reqwest::{Method, blocking::Client, redirect::Policy};
use riot_storage::contained_path;
use rune::Waker;
use serde_json::{Map, Value, json};
use std::{
    fs::File,
    io::{self, Read},
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

const POLL: Duration = Duration::from_secs(2);
const STARTUP_POLL: Duration = Duration::from_millis(250);
const STARTUP_WINDOW: Duration = Duration::from_secs(20);
const IDLE: Duration = Duration::from_secs(60);
const MAX_RESPONSE: u64 = 2 * 1024 * 1024;

pub struct Watch {
    done: Sender<()>,
    stopping: Arc<AtomicBool>,
    settings_write: Arc<Mutex<()>>,
    results: Receiver<Map<String, Value>>,
    pub directory_name: String,
}

impl Watch {
    pub fn start(store: &Store, owner: &str, waker: Waker) -> Option<Self> {
        let profile = store.profiles().iter().find(|p| p.profile_name == owner)?;
        let riot = session::installation(store)?;
        let pbe = profile.is_pbe(store.config("UsePbe").as_bool().unwrap_or(false));
        let directory_name = profile.directory_name.clone();
        let follower = preferences::sync_enabled(store, "SyncGameSettings")
            && preferences::source_profile(store, preferences::LEAGUE_SOURCE)
                .is_some_and(|source| source.directory_name != directory_name);
        let (done, stop) = mpsc::channel();
        let (send, results) = mpsc::channel();
        let stopping = Arc::new(AtomicBool::new(false));
        let stopped = stopping.clone();
        let settings_write = Arc::new(Mutex::new(()));
        let write = settings_write.clone();
        thread::spawn(move || {
            let Some(league) = preferences::league_directory(&riot, pbe) else {
                return;
            };
            run(&league, follower, &stopped, &write, &stop, &send, waker);
        });
        Some(Self {
            done,
            stopping,
            settings_write,
            results,
            directory_name,
        })
    }

    pub fn latest(&self) -> Option<Map<String, Value>> {
        self.results.try_iter().last()
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::Relaxed);
        let _ = self.done.send(());
        // Reads may finish on the old worker. Wait only for an in-flight settings
        // write, and prevent further writes before the switch captures session files.
        drop(self.settings_write.lock());
    }
}

struct Lockfile {
    pid: u32,
    port: u16,
    password: Zeroizing<String>,
}

impl Lockfile {
    fn read(league: &Path) -> Option<Self> {
        let path = contained_path(league, "lockfile", false).ok()?;
        let mut raw = Zeroizing::new(String::new());
        File::open(path)
            .ok()?
            .take(1025)
            .read_to_string(&mut raw)
            .ok()?;
        if raw.len() > 1024 {
            return None;
        }
        let mut fields = raw.trim().split(':');
        if fields.next()? != "LeagueClient" {
            return None;
        }
        let pid = fields.next()?.parse::<u32>().ok().filter(|pid| *pid != 0)?;
        let port = fields
            .next()?
            .parse::<u16>()
            .ok()
            .filter(|port| *port != 0)?;
        let password = fields.next().filter(|value| {
            !value.is_empty()
                && value.len() <= 256
                && value.bytes().all(|byte| byte.is_ascii_graphic())
        })?;
        if fields.next().is_some_and(|scheme| scheme != "https") || fields.next().is_some() {
            return None;
        }
        Some(Self {
            pid,
            port,
            password: Zeroizing::new(password.to_owned()),
        })
    }

    fn request(
        &self,
        client: &Client,
        method: Method,
        route: &str,
        body: Option<&Value>,
    ) -> Option<Value> {
        let mut request = client
            .request(method, format!("https://127.0.0.1:{}{route}", self.port))
            .basic_auth("riot", Some(self.password.as_str()))
            .header("Accept", "application/json");
        if let Some(body) = body {
            request = request.json(body);
        }
        let response = request.send().ok()?.error_for_status().ok()?;
        let mut bytes = Vec::new();
        response
            .take(MAX_RESPONSE + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        if bytes.len() as u64 > MAX_RESPONSE {
            return None;
        }
        if bytes.is_empty() {
            return Some(Value::Null);
        }
        serde_json::from_slice(&bytes).ok()
    }
}

fn run(
    league: &Path,
    follower: bool,
    stopped: &AtomicBool,
    settings_write: &Mutex<()>,
    stop: &Receiver<()>,
    results: &Sender<Map<String, Value>>,
    waker: Waker,
) {
    // LCU serves a self-signed certificate. This dedicated client has no proxy,
    // no redirects, and its only URL is numeric IPv4 loopback.
    let Ok(client) = Client::builder()
        .no_proxy()
        .redirect(Policy::none())
        .timeout(Duration::from_secs(3))
        .tls_danger_accept_invalid_certs(true)
        .build()
    else {
        return;
    };
    let started = Instant::now();
    let mut published = false;
    let mut previous_pid = None;
    let mut tried_injection = false;
    let mut last_fetch = None;
    let mut was_in_game = false;
    loop {
        if stopped.load(Ordering::Relaxed) {
            break;
        }
        let processes = session::process_snapshot().ok();
        let in_game = processes.as_ref().is_some_and(|table| {
            table
                .iter()
                .any(|(image, _)| image.eq_ignore_ascii_case("LeagueofLegends.exe"))
        });
        if was_in_game && !in_game {
            last_fetch = None;
        }
        was_in_game = in_game;
        if !in_game
            && let Some(lock) = Lockfile::read(league)
            && processes.as_ref().is_some_and(|table| {
                table.iter().any(|(image, pid)| {
                    *pid == lock.pid && image.eq_ignore_ascii_case("LeagueClient.exe")
                })
            })
        {
            if previous_pid != Some(lock.pid) {
                previous_pid = Some(lock.pid);
                tried_injection = false;
                last_fetch = None;
            }
            if last_fetch.is_none_or(|last: Instant| last.elapsed() >= IDLE)
                && let Some(stats) = fetch(&client, &lock, stopped)
            {
                last_fetch = Some(Instant::now());
                if results.send(stats).is_err() {
                    break;
                }
                published = true;
                waker();
                if follower && !tried_injection && !stopped.load(Ordering::Relaxed) {
                    tried_injection = true;
                    if let Some(payload) = settings_payload(league) {
                        for (method, route, body) in [
                            (
                                Method::PATCH,
                                "/lol-game-settings/v1/game-settings",
                                payload,
                            ),
                            (Method::POST, "/lol-game-settings/v1/save", json!({})),
                            (
                                Method::POST,
                                "/lol-game-settings/v1/reload-post-game",
                                json!({}),
                            ),
                        ] {
                            let Ok(_writing) = settings_write.lock() else {
                                break;
                            };
                            if stopped.load(Ordering::Relaxed)
                                || lock.request(&client, method, route, Some(&body)).is_none()
                            {
                                break;
                            }
                        }
                    }
                }
            }
        }
        let poll = if !published && started.elapsed() < STARTUP_WINDOW {
            STARTUP_POLL
        } else {
            POLL
        };
        if !matches!(
            stop.recv_timeout(poll),
            Err(mpsc::RecvTimeoutError::Timeout)
        ) {
            break;
        }
    }
}

fn fetch(client: &Client, lock: &Lockfile, stopped: &AtomicBool) -> Option<Map<String, Value>> {
    let data = lock.request(
        client,
        Method::GET,
        "/lol-summoner/v1/current-summoner",
        None,
    )?;
    let mut stats = Map::new();
    let game = data["gameName"].as_str().unwrap_or("").trim();
    let tag = data["tagLine"].as_str().unwrap_or("").trim();
    let display = data["displayName"].as_str().unwrap_or("").trim();
    let name = match (game.is_empty(), tag.is_empty()) {
        (true, _) => display.to_owned(),
        (false, true) => game.to_owned(),
        (false, false) => format!("{game}#{tag}"),
    };
    if name.is_empty() {
        return None;
    }
    stats.insert("summoner_name".into(), json!(name));
    for (source, destination) in [
        ("summonerLevel", "summoner_level"),
        ("profileIconId", "profile_icon_id"),
    ] {
        if let Some(value) = data[source].as_u64() {
            stats.insert(destination.into(), json!(value));
        }
    }
    if stopped.load(Ordering::Relaxed) {
        return None;
    }
    if let Some(data) = lock.request(
        client,
        Method::GET,
        "/lol-ranked/v1/current-ranked-stats",
        None,
    ) && let Some(queues) = data["queues"].as_array()
    {
        let queue = |name| {
            queues
                .iter()
                .find(|queue| queue["queueType"].as_str() == Some(name))
        };
        let solo = queue("RANKED_SOLO_5x5").filter(|value| rank(&value["tier"]).is_some());
        let best = solo
            .or_else(|| queue("RANKED_FLEX_SR"))
            .unwrap_or(&Value::Null);
        save_rank(
            &mut stats,
            rank(&best["tier"]),
            &best["division"],
            &best["leaguePoints"],
        );
        if let Some(tft) = queue("RANKED_TFT") {
            let title = rank(&tft["tier"]).map_or_else(
                || "Unranked".into(),
                |tier| {
                    let division = tft["division"]
                        .as_str()
                        .filter(|value| !matches!(*value, "" | "NA" | "NONE"))
                        .unwrap_or("");
                    format!(
                        "{} · {} LP",
                        format!("{tier} {division}").trim_end(),
                        tft["leaguePoints"].as_i64().unwrap_or(0)
                    )
                },
            );
            stats.insert("tft_rank".into(), json!(title));
        }
    }
    if stats.get("rank_tier").and_then(rank).is_none()
        && !stopped.load(Ordering::Relaxed)
        && let Some(data) = lock.request(client, Method::GET, "/lol-chat/v1/me", None)
        && let Some(tier) = rank(&data["lol"]["rankedLeagueTier"])
    {
        save_rank(
            &mut stats,
            Some(tier),
            &data["lol"]["rankedLeagueDivision"],
            &Value::Null,
        );
    }
    Some(stats)
}

fn rank(value: &Value) -> Option<&str> {
    value
        .as_str()
        .map(str::trim)
        .filter(|tier| !matches!(*tier, "" | "NONE" | "NA" | "UNRANKED"))
}

fn save_rank(stats: &mut Map<String, Value>, tier: Option<&str>, division: &Value, lp: &Value) {
    stats.insert("rank_tier".into(), json!(tier.unwrap_or("UNRANKED")));
    stats.insert(
        "rank_division".into(),
        json!(
            division
                .as_str()
                .filter(|value| *value != "NA")
                .unwrap_or("")
        ),
    );
    stats.insert("rank_lp".into(), json!(lp.as_i64().unwrap_or(0)));
}

fn settings_payload(league: &Path) -> Option<Value> {
    let path = contained_path(league, "Config/PersistedSettings.json", true).ok()?;
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(MAX_RESPONSE)
        .read_to_end(&mut bytes)
        .ok()?;
    let original: Value = serde_json::from_slice(&bytes).ok()?;
    let mut sections = Map::new();
    for file in original["files"].as_array()? {
        for section in file["sections"].as_array().into_iter().flatten() {
            let Some(name) = section["name"].as_str().filter(|name| !name.is_empty()) else {
                continue;
            };
            let Value::Object(target) = sections.entry(name).or_insert_with(|| json!({})) else {
                continue;
            };
            for setting in section["settings"].as_array().into_iter().flatten() {
                if let Some(key) = setting["name"].as_str().filter(|key| !key.is_empty()) {
                    target.insert(key.to_owned(), setting["value"].clone());
                }
            }
        }
    }
    (!sections.is_empty()).then_some(Value::Object(sections))
}

pub fn update_available() -> io::Result<Option<String>> {
    let client = Client::builder()
        .redirect(Policy::none())
        .timeout(Duration::from_secs(6))
        .build()
        .map_err(io::Error::other)?;
    let response = client
        .get("https://api.github.com/repos/arthiee4/RiotSwitcher/releases/latest")
        .header("User-Agent", "RiotSwitcher")
        .header("Accept", "application/vnd.github+json")
        .send()
        .and_then(reqwest::blocking::Response::error_for_status)
        .map_err(io::Error::other)?;
    let mut body = Vec::new();
    response.take(MAX_RESPONSE).read_to_end(&mut body)?;
    let release: Value = serde_json::from_slice(&body)?;
    let tag = release["tag_name"].as_str().unwrap_or("");
    let version = tag
        .split(|c: char| !(c.is_ascii_digit() || c == '.'))
        .find(|part| {
            part.bytes()
                .next()
                .is_some_and(|first| first.is_ascii_digit())
                && part.contains('.')
        });
    let Some(version) = version else {
        return Ok(None);
    };
    let tuple = |version: &str| -> Option<[u32; 3]> {
        let values: Vec<_> = version
            .split('.')
            .map(str::parse::<u32>)
            .collect::<Result<_, _>>()
            .ok()?;
        values.try_into().ok()
    };
    Ok((tuple(version) > tuple(env!("CARGO_PKG_VERSION"))).then(|| version.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watcher_stop_waits_for_settings_write_but_not_for_results() {
        let (done, stop) = mpsc::channel();
        let (results_sender, results) = mpsc::channel();
        let stopping = Arc::new(AtomicBool::new(false));
        let settings_write = Arc::new(Mutex::new(()));
        let watch = Watch {
            done,
            stopping: stopping.clone(),
            settings_write: settings_write.clone(),
            results,
            directory_name: String::new(),
        };
        let writing = settings_write.lock().unwrap();
        let (finished, completion) = mpsc::channel();
        let worker = thread::spawn(move || {
            drop(watch);
            finished.send(()).unwrap();
        });
        let timeout = Duration::from_secs(5);
        stop.recv_timeout(timeout).unwrap();
        assert!(stopping.load(Ordering::Relaxed));
        assert_eq!(
            completion.recv_timeout(Duration::from_millis(50)),
            Err(mpsc::RecvTimeoutError::Timeout),
            "watch stopped while a settings write was in flight"
        );
        drop(writing);
        // Shutdown must finish without waiting for the result producer to close.
        completion.recv_timeout(timeout).unwrap();
        drop(results_sender);
        worker.join().unwrap();
    }
}
