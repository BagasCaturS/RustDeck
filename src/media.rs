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
    pub has_art: bool,
    pub art_seq: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume_percent: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume_muted: Option<bool>,
    pub synced: bool,
    pub lyrics: Vec<LyricLine>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lyrics_source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

pub type MediaArt = Option<(String, Vec<u8>)>;

#[derive(Clone)]
pub struct MediaHandle {
    pub state: Arc<RwLock<MediaState>>,
    pub art: Arc<RwLock<MediaArt>>,
}

impl MediaHandle {
    pub fn spawn(tx: broadcast::Sender<String>) -> Self {
        let state = Arc::new(RwLock::new(MediaState::default()));
        let art = Arc::new(RwLock::new(None));
        let st_clone = state.clone();
        let art_clone = art.clone();

        thread::spawn(move || {
            #[cfg(windows)]
            run_windows_loop(&st_clone, &art_clone, &tx);

            #[cfg(not(windows))]
            {
                let _ = art_clone;
                let mut guard = st_clone.blocking_write();
                guard.last_error = Some("Live media sync requires Windows SMTC".into());
                let _ = tx.send(json!({ "event": "media_state", "state": &*guard }).to_string());
            }
        });

        Self { state, art }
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
        let text = strip_inline_lrc_tags(rest);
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

fn strip_inline_lrc_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(open_idx) = rest.find('<') {
        out.push_str(&rest[..open_idx]);
        let after_open = &rest[open_idx + 1..];
        let Some(close_idx) = after_open.find('>') else {
            out.push_str(&rest[open_idx..]);
            rest = "";
            break;
        };
        let tag = &after_open[..close_idx];
        if parse_lrc_timestamp(tag).is_none() {
            out.push('<');
            out.push_str(tag);
            out.push('>');
        }
        rest = &after_open[close_idx + 1..];
    }
    out.push_str(rest);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[allow(dead_code)]
pub fn decode_base64(input: &str) -> Option<Vec<u8>> {
    fn val(b: u8) -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let clean: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if clean.is_empty() {
        return Some(Vec::new());
    }
    let mut out = Vec::with_capacity((clean.len() / 4) * 3);
    for chunk in clean.chunks(4) {
        if chunk.len() < 2 {
            return None;
        }
        let b0 = val(chunk[0])?;
        let b1 = val(chunk[1])?;
        out.push((b0 << 2) | (b1 >> 4));
        if chunk.len() > 2 && chunk[2] != b'=' {
            let b2 = val(chunk[2])?;
            out.push((b1 << 4) | (b2 >> 2));
            if chunk.len() > 3 && chunk[3] != b'=' {
                let b3 = val(chunk[3])?;
                out.push((b2 << 6) | b3);
            }
        }
    }
    Some(out)
}

#[allow(dead_code)]
fn parse_ttml_timestamp(raw: &str) -> Option<u64> {
    let s = raw.trim().trim_end_matches('s');
    let parts: Vec<&str> = s.split(':').collect();
    let (h, m, sec_str) = match parts.as_slice() {
        [sec] => (0u64, 0u64, *sec),
        [min, sec] => (0u64, min.parse().ok()?, *sec),
        [hr, min, sec] => (hr.parse().ok()?, min.parse().ok()?, *sec),
        _ => return None,
    };
    let (sec_i, ms) = if let Some((whole, frac)) = sec_str.split_once('.') {
        let digits: String = frac.chars().take(3).collect();
        let v: u64 = if digits.is_empty() {
            0
        } else {
            digits.parse().ok()?
        };
        let fms = match digits.len() {
            1 => v.checked_mul(100)?,
            2 => v.checked_mul(10)?,
            _ => v,
        };
        (whole.parse::<u64>().ok()?, fms)
    } else {
        (sec_str.parse::<u64>().ok()?, 0)
    };
    h.checked_mul(3_600_000)?
        .checked_add(m.checked_mul(60_000)?)?
        .checked_add(sec_i.checked_mul(1_000)?)?
        .checked_add(ms)
}

#[allow(dead_code)]
pub fn parse_ttml_simple(ttml: &str) -> Vec<LyricLine> {
    let mut out = Vec::new();
    let mut rest = ttml;
    while let Some(p_idx) = rest.find("<p ") {
        let after_p = &rest[p_idx + 3..];
        let Some(tag_end) = after_p.find('>') else {
            break;
        };
        let attrs = &after_p[..tag_end];
        let after_tag = &after_p[tag_end + 1..];
        let Some(close_idx) = after_tag.find("</p>") else {
            break;
        };
        let body = &after_tag[..close_idx];
        rest = &after_tag[close_idx + 4..];

        let Some(b_idx) = attrs.find("begin=\"") else {
            continue;
        };
        let b_after = &attrs[b_idx + 7..];
        let Some(b_end) = b_after.find('"') else {
            continue;
        };
        let Some(time_ms) = parse_ttml_timestamp(&b_after[..b_end]) else {
            continue;
        };

        let mut text = String::with_capacity(body.len());
        let mut in_tag = false;
        for ch in body.chars() {
            match ch {
                '<' => in_tag = true,
                '>' => in_tag = false,
                _ if !in_tag => text.push(ch),
                _ => {}
            }
        }
        let cleaned = text
            .replace("&amp;", "&")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&#39;", "'")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if !cleaned.is_empty() {
            out.push(LyricLine {
                time_ms,
                text: cleaned,
            });
        }
    }
    out.sort_by_key(|l| l.time_ms);
    out
}

fn parse_lrc_timestamp(tag: &str) -> Option<u64> {
    let (min_str, sec_part) = tag.split_once(':')?;
    let mins: u64 = min_str.trim().parse().ok()?;
    let (sec_str, frac_ms) = if let Some((s, frac)) = sec_part.split_once('.') {
        let digits: String = frac.trim().chars().take(3).collect();
        let value: u64 = if digits.is_empty() {
            0
        } else {
            digits.parse().ok()?
        };
        let ms = match digits.len() {
            1 => value.checked_mul(100)?,
            2 => value.checked_mul(10)?,
            _ => value,
        };
        (s, ms)
    } else {
        (sec_part, 0)
    };
    let secs: u64 = sec_str.trim().parse().ok()?;
    mins.checked_mul(60_000)?
        .checked_add(secs.checked_mul(1_000)?)?
        .checked_add(frac_ms)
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

fn fetch_lyrics(
    title: &str,
    artist: &str,
    album: &str,
    duration_ms: u64,
) -> (bool, Vec<LyricLine>, Option<String>, Option<String>) {
    let title = title.trim();
    if title.is_empty() {
        return (false, Vec::new(), None, None);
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
        .set(
            "User-Agent",
            concat!(
                "RemoteDeck/",
                env!("CARGO_PKG_VERSION"),
                " (local desktop controller)"
            ),
        )
        .call()
        && let Ok(val) = resp.into_json::<Value>()
        && let Some(parsed) = extract_lyrics_from_record(&val)
    {
        return (parsed.0, parsed.1, Some("LRCLIB".into()), None);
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
        .set(
            "User-Agent",
            concat!(
                "RemoteDeck/",
                env!("CARGO_PKG_VERSION"),
                " (local desktop controller)"
            ),
        )
        .call()
    {
        Ok(resp) => match resp.into_json::<Value>() {
            Ok(Value::Array(items)) => {
                // Prefer any record with syncedLyrics first.
                for item in &items {
                    if let Some((true, lines)) = extract_lyrics_from_record(item) {
                        return (true, lines, Some("LRCLIB".into()), None);
                    }
                }
                for item in &items {
                    if let Some((false, lines)) = extract_lyrics_from_record(item) {
                        return (false, lines, Some("LRCLIB".into()), None);
                    }
                }
                (
                    false,
                    Vec::new(),
                    None,
                    Some("No lyrics found on LRCLIB".into()),
                )
            }
            _ => (
                false,
                Vec::new(),
                None,
                Some("Unexpected LRCLIB search response".into()),
            ),
        },
        Err(e) => (
            false,
            Vec::new(),
            None,
            Some(format!("LRCLIB lookup failed: {e}")),
        ),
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
fn open_endpoint_volume()
-> Result<windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume, String> {
    use windows::Win32::{
        Media::Audio::{
            Endpoints::IAudioEndpointVolume, IMMDeviceEnumerator, MMDeviceEnumerator, eConsole,
            eRender,
        },
        System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx},
    };
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let enumerator: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
            .map_err(|e| format!("CoCreateInstance failed: {e}"))?;
    let device = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }
        .map_err(|e| format!("GetDefaultAudioEndpoint failed: {e}"))?;
    unsafe { device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) }
        .map_err(|e| format!("Activate IAudioEndpointVolume failed: {e}"))
}

#[cfg(windows)]
pub fn get_master_volume() -> Option<(u8, bool)> {
    let ep = open_endpoint_volume().ok()?;
    let level = unsafe { ep.GetMasterVolumeLevelScalar() }.ok()?;
    let muted = unsafe { ep.GetMute() }.ok()?.as_bool();
    let pct = (level.clamp(0.0, 1.0) * 100.0).round() as u8;
    Some((pct, muted))
}

#[cfg(windows)]
pub fn set_master_volume(percent: u8) -> Result<(), String> {
    let ep = open_endpoint_volume()?;
    let scalar = (percent.min(100) as f32) / 100.0;
    unsafe { ep.SetMasterVolumeLevelScalar(scalar, std::ptr::null()) }
        .map_err(|e| format!("SetMasterVolumeLevelScalar failed: {e}"))
}

#[cfg(windows)]
pub fn seek_current_session(position_ms: u64) -> Result<(), String> {
    use windows::{
        Media::Control::GlobalSystemMediaTransportControlsSessionManager,
        Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx},
    };
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let mgr = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
        .and_then(|op| op.get())
        .map_err(|e| format!("SMTC manager unavailable: {e}"))?;
    let session = mgr
        .GetCurrentSession()
        .map_err(|e| format!("no active media session: {e}"))?;
    let start_ticks = session
        .GetTimelineProperties()
        .and_then(|t| t.StartTime())
        .map(|t| t.Duration.max(0))
        .unwrap_or(0);
    let target_ticks = start_ticks.saturating_add((position_ms as i64).saturating_mul(10_000));
    session
        .TryChangePlaybackPositionAsync(target_ticks)
        .and_then(|op| op.get())
        .map_err(|e| format!("seek failed: {e}"))?;
    Ok(())
}

#[cfg(not(windows))]
#[allow(dead_code)]
pub fn set_master_volume(_percent: u8) -> Result<(), String> {
    Err("only supported on Windows".into())
}

#[cfg(not(windows))]
#[allow(dead_code)]
pub fn seek_current_session(_position_ms: u64) -> Result<(), String> {
    Err("only supported on Windows".into())
}

#[cfg(windows)]
fn read_thumbnail_bytes(
    props: &windows::Media::Control::GlobalSystemMediaTransportControlsSessionMediaProperties,
) -> MediaArt {
    use windows::Storage::Streams::DataReader;
    let thumb_ref = props.Thumbnail().ok()?;
    let stream = thumb_ref.OpenReadAsync().ok()?.get().ok()?;
    let size = stream.Size().ok()?;
    if size == 0 || size > 4 * 1024 * 1024 {
        return None;
    }
    let raw_ct = stream
        .ContentType()
        .map(|h| h.to_string_lossy())
        .unwrap_or_default();
    let content_type = if raw_ct.starts_with("image/") {
        raw_ct
    } else {
        "image/jpeg".to_string()
    };
    let reader = DataReader::CreateDataReader(&stream).ok()?;
    reader.LoadAsync(size as u32).ok()?.get().ok()?;
    let mut buf = vec![0u8; size as usize];
    reader.ReadBytes(&mut buf).ok()?;
    Some((content_type, buf))
}

#[cfg(windows)]
fn run_windows_loop(
    state: &Arc<RwLock<MediaState>>,
    art: &Arc<RwLock<MediaArt>>,
    tx: &broadcast::Sender<String>,
) {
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
    let mut art_seq: u64 = 0;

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

        let vol = get_master_volume();
        let (volume_percent, volume_muted) = match vol {
            Some((p, m)) => (Some(p), Some(m)),
            None => (None, None),
        };

        let session = match mgr.GetCurrentSession() {
            Ok(s) => s,
            Err(_) => {
                if !last_track_key.is_empty() {
                    last_track_key.clear();
                    last_snapshot_key.clear();
                    *art.blocking_write() = None;
                    {
                        let mut guard = state.blocking_write();
                        *guard = MediaState {
                            volume_percent,
                            volume_muted,
                            ..MediaState::default()
                        };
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

        let props_opt = session
            .TryGetMediaPropertiesAsync()
            .and_then(|op| op.get())
            .ok();
        let (title, artist, album) = match props_opt.as_ref() {
            Some(props) => (
                props
                    .Title()
                    .map(|h| h.to_string_lossy())
                    .unwrap_or_default(),
                props
                    .Artist()
                    .map(|h| h.to_string_lossy())
                    .unwrap_or_default(),
                props
                    .AlbumTitle()
                    .map(|h| h.to_string_lossy())
                    .unwrap_or_default(),
            ),
            None => (String::new(), String::new(), String::new()),
        };

        let playing = session
            .GetPlaybackInfo()
            .and_then(|info| info.PlaybackStatus())
            .map(|st| st == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing)
            .unwrap_or(false);

        let (position_ms, duration_ms) = match session.GetTimelineProperties() {
            Ok(tl) => {
                let pos = tl
                    .Position()
                    .map(|t| (t.Duration.max(0) / 10_000) as u64)
                    .unwrap_or(0);
                let end = tl
                    .EndTime()
                    .map(|t| (t.Duration.max(0) / 10_000) as u64)
                    .unwrap_or(0);
                let start = tl
                    .StartTime()
                    .map(|t| (t.Duration.max(0) / 10_000) as u64)
                    .unwrap_or(0);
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
            let fetched_art = props_opt.as_ref().and_then(read_thumbnail_bytes);
            let has_art = fetched_art.is_some();
            if has_art {
                art_seq = art_seq.wrapping_add(1);
            }
            *art.blocking_write() = fetched_art;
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
                guard.has_art = has_art;
                guard.art_seq = art_seq;
                guard.volume_percent = volume_percent;
                guard.volume_muted = volume_muted;
                guard.synced = false;
                guard.lyrics.clear();
                guard.lyrics_source = None;
                guard.last_error = None;
            }
            broadcast_state(state, tx);

            if !title.trim().is_empty() {
                let state_clone = state.clone();
                let tx_clone = tx.clone();
                let fetch_title = title.clone();
                let fetch_artist = artist.clone();
                let fetch_album = album.clone();
                let fetch_key = track_key.clone();
                thread::spawn(move || {
                    let (synced, lyrics, source, err) =
                        fetch_lyrics(&fetch_title, &fetch_artist, &fetch_album, duration_ms);
                    let mut guard = state_clone.blocking_write();
                    if format!("{}\0{}", guard.artist, guard.title) != fetch_key {
                        return;
                    }
                    guard.synced = synced;
                    guard.lyrics = lyrics;
                    guard.lyrics_source = source;
                    guard.last_error = err;
                    drop(guard);
                    broadcast_state(&state_clone, &tx_clone);
                });
            }
            last_snapshot_key = format!(
                "{playing}|{position_ms}|{duration_ms}|{volume_percent:?}|{volume_muted:?}"
            );
        } else {
            // Re-broadcast when play state, duration, position, or master volume updates.
            let pos_bucket = position_ms / 1_000;
            let snap_key =
                format!("{playing}|{pos_bucket}|{duration_ms}|{volume_percent:?}|{volume_muted:?}");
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
                    guard.volume_percent = volume_percent;
                    guard.volume_muted = volume_muted;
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

    #[test]
    fn handles_malformed_lrc_timestamps() {
        assert_eq!(parse_lrc_timestamp("00:12.éé"), None);
        assert_eq!(
            parse_lrc_timestamp(&format!("{u64_max}:00", u64_max = u64::MAX)),
            None
        );
        let lines = parse_lrc("[00:12.éé] broken\n[00:12.50] good\n");
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].time_ms, 12_500);
        assert_eq!(lines[0].text, "good");
    }

    #[test]
    fn strips_inline_word_lrc_tags() {
        let lines = parse_lrc("[00:10.00] <00:10.00>Hello <00:10.50>world\n");
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].time_ms, 10_000);
        assert_eq!(lines[0].text, "Hello world");
    }

    #[test]
    fn parses_ttml_lines_and_decodes_base64() {
        let ttml = r#"<div><p begin="00:01:02.500"><span>First</span> line</p><p begin="01:05.20">Second &amp; final</p></div>"#;
        let lines = parse_ttml_simple(ttml);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].time_ms, 62_500);
        assert_eq!(lines[0].text, "First line");
        assert_eq!(lines[1].time_ms, 65_200);
        assert_eq!(lines[1].text, "Second & final");

        let decoded = decode_base64("WzAwOjEyLjUwXSBIZWxsbw==").unwrap();
        assert_eq!(String::from_utf8(decoded).unwrap(), "[00:12.50] Hello");
    }
}
