use std::{
    sync::Arc,
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{RwLock, broadcast};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LyricLine {
    pub time_ms: u64,
    pub text: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct MediaState {
    pub available: bool,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub source_app: String,
    pub playing: bool,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub updated_at_ms: u64,
    pub synced: bool,
    pub lyrics: Vec<LyricLine>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

#[derive(Clone)]
pub struct MediaHandle {
    pub state: Arc<RwLock<MediaState>>,
}

impl MediaHandle {
    pub fn spawn(tx: broadcast::Sender<String>) -> Self {
        let state = Arc::new(RwLock::new(MediaState::default()));
        let st_clone = state.clone();

        thread::spawn(move || {
            #[cfg(windows)]
            run_windows_loop(&st_clone, &tx);

            #[cfg(not(windows))]
            {
                let mut guard = st_clone.blocking_write();
                guard.last_error = Some("Live media sync requires Windows SMTC".into());
                let _ = tx.send(json!({ "event": "media_state", "state": &*guard }).to_string());
            }
        });

        Self { state }
    }
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn url_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 2);
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub fn parse_lrc(lrc: &str) -> Vec<LyricLine> {
    let mut out = Vec::new();
    for raw_line in lrc.lines() {
        let mut rest = raw_line.trim();
        let mut timestamps = Vec::new();

        while let Some(after_open) = rest.strip_prefix('[') {
            let Some(close_idx) = after_open.find(']') else {
                break;
            };
            let tag = &after_open[..close_idx];
            if let Some(ms) = parse_lrc_timestamp(tag) {
                timestamps.push(ms);
            }
            rest = after_open[close_idx + 1..].trim_start();
        }

        if timestamps.is_empty() {
            continue;
        }
        let text = rest.trim().to_string();
        for time_ms in timestamps {
            out.push(LyricLine {
                time_ms,
                text: text.clone(),
            });
        }
    }
    out.sort_by_key(|l| l.time_ms);
    out.retain(|l| !l.text.is_empty());
    out
}

fn parse_lrc_timestamp(tag: &str) -> Option<u64> {
    let (min_str, sec_part) = tag.split_once(':')?;
    let mins: u64 = min_str.trim().parse().ok()?;
    let (sec_str, frac_ms) = if let Some((s, frac)) = sec_part.split_once('.') {
        let frac = frac.trim();
        let ms = match frac.len() {
            0 => 0,
            1 => frac.parse::<u64>().ok()? * 100,
            2 => frac.parse::<u64>().ok()? * 10,
            _ => frac[..3].parse::<u64>().ok()?,
        };
        (s, ms)
    } else {
        (sec_part, 0)
    };
    let secs: u64 = sec_str.trim().parse().ok()?;
    Some(mins * 60_000 + secs * 1_000 + frac_ms)
}

fn parse_plain_lyrics(plain: &str) -> Vec<LyricLine> {
    plain
        .lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .enumerate()
        .map(|(idx, line)| LyricLine {
            time_ms: idx as u64,
            text: line.to_string(),
        })
        .collect()
}

fn fetch_lyrics(title: &str, artist: &str, album: &str, duration_ms: u64) -> (bool, Vec<LyricLine>, Option<String>) {
    let title = title.trim();
    if title.is_empty() {
        return (false, Vec::new(), None);
    }

    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(6))
        .build();

    let mut get_url = format!(
        "https://lrclib.net/api/get?track_name={}&artist_name={}",
        url_encode(title),
        url_encode(artist.trim())
    );
    if !album.trim().is_empty() {
        get_url.push_str(&format!("&album_name={}", url_encode(album.trim())));
    }
    if (1_000..=3_600_000).contains(&duration_ms) {
        get_url.push_str(&format!("&duration={}", duration_ms / 1_000));
    }

    if let Ok(resp) = agent
        .get(&get_url)
        .set("User-Agent", "RemoteDeck/0.3 (local desktop controller)")
        .call()
        && let Ok(val) = resp.into_json::<Value>()
        && let Some(parsed) = extract_lyrics_from_record(&val)
    {
        return (parsed.0, parsed.1, None);
    }

    // Fallback search works well when YouTube Music/ytm-rs titles include extra suffixes.
    let q = if artist.trim().is_empty() {
        title.to_string()
    } else {
        format!("{title} {}", artist.trim())
    };
    let search_url = format!("https://lrclib.net/api/search?q={}", url_encode(&q));
    match agent
        .get(&search_url)
        .set("User-Agent", "RemoteDeck/0.3 (local desktop controller)")
        .call()
    {
        Ok(resp) => match resp.into_json::<Value>() {
            Ok(Value::Array(items)) => {
                // Prefer any record with syncedLyrics first.
                for item in &items {
                    if let Some((true, lines)) = extract_lyrics_from_record(item) {
                        return (true, lines, None);
                    }
                }
                for item in &items {
                    if let Some((false, lines)) = extract_lyrics_from_record(item) {
                        return (false, lines, None);
                    }
                }
                (false, Vec::new(), Some("No lyrics found on LRCLIB".into()))
            }
            _ => (false, Vec::new(), Some("Unexpected LRCLIB search response".into())),
        },
        Err(e) => (false, Vec::new(), Some(format!("LRCLIB lookup failed: {e}"))),
    }
}

fn extract_lyrics_from_record(val: &Value) -> Option<(bool, Vec<LyricLine>)> {
    if let Some(synced) = val.get("syncedLyrics").and_then(|v| v.as_str()) {
        let lines = parse_lrc(synced);
        if !lines.is_empty() {
            return Some((true, lines));
        }
    }
    if let Some(plain) = val.get("plainLyrics").and_then(|v| v.as_str()) {
        let lines = parse_plain_lyrics(plain);
        if !lines.is_empty() {
            return Some((false, lines));
        }
    }
    None
}

fn broadcast_state(state: &Arc<RwLock<MediaState>>, tx: &broadcast::Sender<String>) {
    let guard = state.blocking_read();
    let payload = json!({
        "event": "media_state",
        "state": &*guard,
    });
    let _ = tx.send(payload.to_string());
}

#[cfg(windows)]
fn run_windows_loop(state: &Arc<RwLock<MediaState>>, tx: &broadcast::Sender<String>) {
    use windows::{
        Media::Control::{
            GlobalSystemMediaTransportControlsSessionManager,
            GlobalSystemMediaTransportControlsSessionPlaybackStatus,
        },
        Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx},
    };

    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };

    let mut manager: Option<GlobalSystemMediaTransportControlsSessionManager> = None;
    let mut last_track_key = String::new();
    let mut last_snapshot_key = String::new();

    loop {
        if manager.is_none() {
            match GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
                .and_then(|op| op.get())
            {
                Ok(m) => manager = Some(m),
                Err(e) => {
                    {
                        let mut guard = state.blocking_write();
                        guard.available = false;
                        guard.last_error = Some(format!("SMTC init failed: {e}"));
                    }
                    broadcast_state(state, tx);
                    thread::sleep(Duration::from_secs(3));
                    continue;
                }
            }
        }

        let Some(ref mgr) = manager else {
            thread::sleep(Duration::from_secs(1));
            continue;
        };

        let session = match mgr.GetCurrentSession() {
            Ok(s) => s,
            Err(_) => {
                if !last_track_key.is_empty() {
                    last_track_key.clear();
                    last_snapshot_key.clear();
                    {
                        let mut guard = state.blocking_write();
                        *guard = MediaState::default();
                    }
                    broadcast_state(state, tx);
                }
                thread::sleep(Duration::from_millis(1200));
                continue;
            }
        };

        let source_app = session
            .SourceAppUserModelId()
            .map(|h| h.to_string_lossy())
            .unwrap_or_default();

        let (title, artist, album) = match session.TryGetMediaPropertiesAsync().and_then(|op| op.get()) {
            Ok(props) => (
                props.Title().map(|h| h.to_string_lossy()).unwrap_or_default(),
                props.Artist().map(|h| h.to_string_lossy()).unwrap_or_default(),
                props.AlbumTitle().map(|h| h.to_string_lossy()).unwrap_or_default(),
            ),
            Err(_) => (String::new(), String::new(), String::new()),
        };

        let playing = session
            .GetPlaybackInfo()
            .and_then(|info| info.PlaybackStatus())
            .map(|st| st == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing)
            .unwrap_or(false);

        let (position_ms, duration_ms) = match session.GetTimelineProperties() {
            Ok(tl) => {
                let pos = tl.Position().map(|t| (t.Duration.max(0) / 10_000) as u64).unwrap_or(0);
                let end = tl.EndTime().map(|t| (t.Duration.max(0) / 10_000) as u64).unwrap_or(0);
                let start = tl.StartTime().map(|t| (t.Duration.max(0) / 10_000) as u64).unwrap_or(0);
                (pos.saturating_sub(start), end.saturating_sub(start))
            }
            Err(_) => (0, 0),
        };

        let track_key = format!("{artist}\0{title}");
        let track_changed = track_key != last_track_key;
        let updated_at_ms = now_unix_ms();

        // Broadcast immediate metadata update on track change before slow HTTP lyrics lookup.
        if track_changed {
            last_track_key = track_key.clone();
            {
                let mut guard = state.blocking_write();
                guard.available = !title.is_empty();
                guard.title = title.clone();
                guard.artist = artist.clone();
                guard.album = album.clone();
                guard.source_app = source_app.clone();
                guard.playing = playing;
                guard.position_ms = position_ms;
                guard.duration_ms = duration_ms;
                guard.updated_at_ms = updated_at_ms;
                guard.synced = false;
                guard.lyrics.clear();
                guard.last_error = None;
            }
            broadcast_state(state, tx);

            if !title.trim().is_empty() {
                let (synced, lyrics, err) = fetch_lyrics(&title, &artist, &album, duration_ms);
                // Only apply if track hasn't changed while fetching.
                if last_track_key == track_key {
                    let mut guard = state.blocking_write();
                    guard.synced = synced;
                    guard.lyrics = lyrics;
                    guard.last_error = err;
                }
                broadcast_state(state, tx);
            }
            last_snapshot_key = format!("{playing}|{position_ms}|{duration_ms}");
        } else {
            // Re-broadcast when play state, duration, or position updates significantly.
            let pos_bucket = position_ms / 1_000;
            let snap_key = format!("{playing}|{pos_bucket}|{duration_ms}");
            if snap_key != last_snapshot_key {
                last_snapshot_key = snap_key;
                {
                    let mut guard = state.blocking_write();
                    guard.available = !title.is_empty();
                    guard.source_app = source_app;
                    guard.playing = playing;
                    guard.position_ms = position_ms;
                    guard.duration_ms = duration_ms;
                    guard.updated_at_ms = updated_at_ms;
                }
                broadcast_state(state, tx);
            }
        }

        thread::sleep(Duration::from_millis(1000));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_synced_lrc_timestamps() {
        let sample = "\
[ti:Neon Harbor]
[00:12.50] First line
[01:05.125] Second line
[00:12.50][00:45.00] Repeated line
";
        let lines = parse_lrc(sample);
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[0].time_ms, 12_500);
        assert_eq!(lines[0].text, "First line");
        assert_eq!(lines[2].time_ms, 45_000);
        assert_eq!(lines[2].text, "Repeated line");
        assert_eq!(lines[3].time_ms, 65_125);
    }

    #[test]
    fn url_encodes_query_params() {
        assert_eq!(url_encode("Hello World!"), "Hello+World%21");
    }
}
