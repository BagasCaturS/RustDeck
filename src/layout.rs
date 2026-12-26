use std::{collections::HashSet, fs, path::Path};

use serde::{Deserialize, Serialize};

use crate::protocol::{
    MediaAction, parse_hotkey, validate_action, validate_app_target, validate_url,
};

fn default_span() -> f32 {
    1.0
}

fn is_valid_span(v: f32) -> bool {
    v.is_finite() && (0.5..=6.0).contains(&v) && ((v * 2.0).round() - v * 2.0).abs() < 1e-4
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WidgetKind {
    Media,
    MediaPlayer,
    VolumeSlider,
    Lyrics,
    Hotkey,
    OpenUrl,
    LaunchApp,
    WindowSwitcher,
    Clock,
    Timer,
    Stopwatch,
    Weather,
    PowerLock,
    Discord,
    Sequence,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SequenceStep {
    pub action: String,
    #[serde(default)]
    pub payload: Option<String>,
    #[serde(default)]
    pub delay_ms: u64,
}

pub fn validate_sequence(raw: &str) -> Result<Vec<SequenceStep>, String> {
    let mut steps: Vec<SequenceStep> =
        serde_json::from_str(raw).map_err(|e| format!("invalid sequence json: {e}"))?;
    if steps.is_empty() || steps.len() > 10 {
        return Err("sequence must contain 1 to 10 steps".into());
    }
    for step in &mut steps {
        step.action = step.action.trim().to_string();
        if step.action.is_empty() {
            return Err("sequence step action cannot be empty".into());
        }
        if step.delay_ms > 10_000 {
            return Err("sequence step delay_ms cannot exceed 10000".into());
        }
        validate_action(&step.action, step.payload.as_deref())?;
    }
    Ok(steps)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WidgetItem {
    pub id: String,
    pub label: String,
    pub icon: String,
    pub kind: WidgetKind,
    #[serde(default)]
    pub payload: String,
    #[serde(default = "default_span")]
    pub col_span: f32,
    #[serde(default = "default_span")]
    pub row_span: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PageConfig {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub columns: u8,
    #[serde(default)]
    pub auto_app: String,
    pub widgets: Vec<WidgetItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayoutConfig {
    pub pages: Vec<PageConfig>,
}

#[derive(Debug, Deserialize)]
struct LegacyLayoutConfig {
    columns: u8,
    widgets: Vec<WidgetItem>,
}

impl Default for LayoutConfig {
    fn default() -> Self {
        Self {
            pages: vec![
                PageConfig {
                    id: "home".into(),
                    name: "Home".into(),
                    icon: "home".into(),
                    columns: 5,
                    auto_app: String::new(),
                    widgets: vec![
                        WidgetItem {
                            id: "player".into(),
                            label: "Now Playing".into(),
                            icon: "music".into(),
                            kind: WidgetKind::MediaPlayer,
                            payload: "Neon Harbor|Glass Coast".into(),
                            col_span: 2.0,
                            row_span: 3.0,
                        },
                        WidgetItem {
                            id: "lyrics".into(),
                            label: "Lyrics".into(),
                            icon: "chat".into(),
                            kind: WidgetKind::Lyrics,
                            payload: String::new(),
                            col_span: 3.0,
                            row_span: 2.0,
                        },
                        WidgetItem {
                            id: "vol".into(),
                            label: "Media".into(),
                            icon: "volup".into(),
                            kind: WidgetKind::VolumeSlider,
                            payload: String::new(),
                            col_span: 3.0,
                            row_span: 1.0,
                        },
                        WidgetItem {
                            id: "clock".into(),
                            label: "Clock".into(),
                            icon: "clock".into(),
                            kind: WidgetKind::Clock,
                            payload: String::new(),
                            col_span: 2.0,
                            row_span: 1.0,
                        },
                        WidgetItem {
                            id: "mic".into(),
                            label: "Mic".into(),
                            icon: "mic".into(),
                            kind: WidgetKind::Hotkey,
                            payload: "ctrl+shift+m".into(),
                            col_span: 1.0,
                            row_span: 1.0,
                        },
                        WidgetItem {
                            id: "headset".into(),
                            label: "Headset".into(),
                            icon: "headphones".into(),
                            kind: WidgetKind::Hotkey,
                            payload: "ctrl+shift+d".into(),
                            col_span: 1.0,
                            row_span: 1.0,
                        },
                    ],
                },
                PageConfig {
                    id: "controls".into(),
                    name: "Controls".into(),
                    icon: "sliders".into(),
                    columns: 3,
                    auto_app: String::new(),
                    widgets: vec![
                        WidgetItem {
                            id: "prev".into(),
                            label: "Prev".into(),
                            icon: "prev".into(),
                            kind: WidgetKind::Media,
                            payload: "prev_track".into(),
                            col_span: 1.0,
                            row_span: 1.0,
                        },
                        WidgetItem {
                            id: "play".into(),
                            label: "Play/Pause".into(),
                            icon: "play".into(),
                            kind: WidgetKind::Media,
                            payload: "play_pause".into(),
                            col_span: 1.0,
                            row_span: 1.0,
                        },
                        WidgetItem {
                            id: "next".into(),
                            label: "Next".into(),
                            icon: "next".into(),
                            kind: WidgetKind::Media,
                            payload: "next_track".into(),
                            col_span: 1.0,
                            row_span: 1.0,
                        },
                        WidgetItem {
                            id: "voldown".into(),
                            label: "Vol -".into(),
                            icon: "voldown".into(),
                            kind: WidgetKind::Media,
                            payload: "volume_down".into(),
                            col_span: 1.0,
                            row_span: 1.0,
                        },
                        WidgetItem {
                            id: "mute".into(),
                            label: "Mute".into(),
                            icon: "mute".into(),
                            kind: WidgetKind::Media,
                            payload: "volume_mute".into(),
                            col_span: 1.0,
                            row_span: 1.0,
                        },
                        WidgetItem {
                            id: "volup".into(),
                            label: "Vol +".into(),
                            icon: "volup".into(),
                            kind: WidgetKind::Media,
                            payload: "volume_up".into(),
                            col_span: 1.0,
                            row_span: 1.0,
                        },
                        WidgetItem {
                            id: "timer".into(),
                            label: "Focus 25m".into(),
                            icon: "timer".into(),
                            kind: WidgetKind::Timer,
                            payload: "25".into(),
                            col_span: 1.0,
                            row_span: 1.0,
                        },
                        WidgetItem {
                            id: "lock".into(),
                            label: "Lock PC".into(),
                            icon: "lock".into(),
                            kind: WidgetKind::PowerLock,
                            payload: String::new(),
                            col_span: 1.0,
                            row_span: 1.0,
                        },
                    ],
                },
                PageConfig {
                    id: "discord".into(),
                    name: "Discord".into(),
                    icon: "chat".into(),
                    columns: 1,
                    auto_app: "discord".into(),
                    widgets: vec![WidgetItem {
                        id: "discord-hub".into(),
                        label: "Discord".into(),
                        icon: "chat".into(),
                        kind: WidgetKind::Discord,
                        payload: String::new(),
                        col_span: 1.0,
                        row_span: 1.0,
                    }],
                },
            ],
        }
    }
}

pub fn validate_layout(cfg: &LayoutConfig) -> Result<(), String> {
    if cfg.pages.is_empty() || cfg.pages.len() > 12 {
        return Err("pages count must be between 1 and 12".into());
    }
    let mut page_ids = HashSet::new();
    for p in &cfg.pages {
        if p.id.trim().is_empty() || p.name.trim().is_empty() {
            return Err("page id and name cannot be empty".into());
        }
        if !page_ids.insert(p.id.as_str()) {
            return Err(format!("duplicate page id: {}", p.id));
        }
        if !(1..=6).contains(&p.columns) {
            return Err("columns must be between 1 and 6".into());
        }
        if p.widgets.len() > 32 {
            return Err("maximum 32 widgets per page".into());
        }
        let mut widget_ids = HashSet::new();
        for w in &p.widgets {
            if w.id.trim().is_empty() || w.label.trim().is_empty() {
                return Err("widget id and label cannot be empty".into());
            }
            if !widget_ids.insert(w.id.as_str()) {
                return Err(format!("duplicate widget id: {}", w.id));
            }
            if !is_valid_span(w.col_span) || !is_valid_span(w.row_span) {
                return Err(
                    "widget col_span and row_span must be between 0.5 and 6 in 0.5 steps".into(),
                );
            }
            match w.kind {
                WidgetKind::Media => {
                    if MediaAction::from_str(&w.payload).is_none() {
                        return Err(format!("invalid media payload: {}", w.payload));
                    }
                }
                WidgetKind::Hotkey => {
                    parse_hotkey(&w.payload)?;
                }
                WidgetKind::OpenUrl => {
                    validate_url(&w.payload)?;
                }
                WidgetKind::LaunchApp => {
                    validate_app_target(&w.payload)?;
                }
                WidgetKind::Sequence => {
                    validate_sequence(&w.payload)?;
                }
                WidgetKind::Weather => {
                    if w.payload.trim().is_empty() {
                        return Err("weather city cannot be empty".into());
                    }
                    if w.payload.chars().count() > 80 {
                        return Err("weather city is too long".into());
                    }
                }
                WidgetKind::MediaPlayer
                | WidgetKind::VolumeSlider
                | WidgetKind::Lyrics
                | WidgetKind::WindowSwitcher
                | WidgetKind::Clock
                | WidgetKind::Timer
                | WidgetKind::Stopwatch
                | WidgetKind::PowerLock
                | WidgetKind::Discord => {}
            }
        }
    }
    Ok(())
}

pub fn parse_layout_json(raw: &str) -> Result<LayoutConfig, String> {
    if let Ok(cfg) = serde_json::from_str::<LayoutConfig>(raw) {
        validate_layout(&cfg)?;
        return Ok(cfg);
    }
    if let Ok(legacy) = serde_json::from_str::<LegacyLayoutConfig>(raw) {
        let migrated = LayoutConfig {
            pages: vec![PageConfig {
                id: "home".into(),
                name: "Home".into(),
                icon: "home".into(),
                columns: legacy.columns,
                auto_app: String::new(),
                widgets: legacy.widgets,
            }],
        };
        validate_layout(&migrated)?;
        return Ok(migrated);
    }
    Err("invalid layout json".into())
}

pub fn resolve_persistent_path(file_name: &str) -> std::path::PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(std::path::PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.join("RemoteDeck"))
        .or_else(|| {
            std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(|d| d.to_path_buf()))
        })
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    let _ = fs::create_dir_all(&base);
    let target = base.join(file_name);

    // One-time migration from legacy CWD or exe-dir file so existing layouts are preserved.
    if !target.exists() {
        let mut candidates = vec![std::path::PathBuf::from(file_name)];
        if let Ok(exe) = std::env::current_exe()
            && let Some(dir) = exe.parent()
        {
            candidates.push(dir.join(file_name));
        }
        for legacy in candidates {
            if legacy != target && legacy.is_file() && fs::copy(&legacy, &target).is_ok() {
                break;
            }
        }
    }
    target
}

pub fn load_layout(path: &Path) -> LayoutConfig {
    let bak = path.with_extension("json.bak");
    match fs::read_to_string(path) {
        Ok(raw) => match parse_layout_json(&raw) {
            Ok(cfg) => cfg,
            Err(err) => {
                eprintln!("Warning: failed to load {}: {err}", path.display());
                let corrupt = path.with_extension("json.corrupt.bak");
                let _ = fs::copy(path, &corrupt);
                if let Ok(bak_raw) = fs::read_to_string(&bak)
                    && let Ok(cfg) = parse_layout_json(&bak_raw)
                {
                    eprintln!("Recovered layout from backup {}", bak.display());
                    let _ = save_layout_inner(path, &cfg, false);
                    return cfg;
                }
                LayoutConfig::default()
            }
        },
        Err(_) => {
            if let Ok(bak_raw) = fs::read_to_string(&bak)
                && let Ok(cfg) = parse_layout_json(&bak_raw)
            {
                let _ = save_layout(path, &cfg);
                return cfg;
            }
            let default = LayoutConfig::default();
            let _ = save_layout(path, &default);
            default
        }
    }
}

pub fn write_atomic(path: &Path, content: &str, backup: bool) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| format!("create dir failed: {e}"))?;
    }
    if backup && path.is_file() {
        let bak = path.with_extension("json.bak");
        let _ = fs::copy(path, &bak);
    }
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, content).map_err(|e| format!("write temp failed: {e}"))?;
    if fs::rename(&tmp, path).is_err() {
        fs::write(path, content).map_err(|e| format!("write failed: {e}"))?;
        let _ = fs::remove_file(&tmp);
    }
    Ok(())
}

fn save_layout_inner(path: &Path, cfg: &LayoutConfig, backup: bool) -> Result<(), String> {
    validate_layout(cfg)?;
    let raw = serde_json::to_string_pretty(cfg).map_err(|e| format!("serialize failed: {e}"))?;
    write_atomic(path, &raw, backup)
}

pub fn save_layout(path: &Path, cfg: &LayoutConfig) -> Result<(), String> {
    save_layout_inner(path, cfg, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_layout_is_valid() {
        let cfg = LayoutConfig::default();
        assert_eq!(cfg.pages.len(), 3);
        assert!(validate_layout(&cfg).is_ok());
    }

    #[test]
    fn migrates_legacy_flat_layout_with_default_spans() {
        let raw = r#"{"columns":2,"widgets":[{"id":"p","label":"Play","icon":"play","kind":"media","payload":"play_pause"}]}"#;
        let cfg = parse_layout_json(raw).unwrap();
        assert_eq!(cfg.pages.len(), 1);
        assert_eq!(cfg.pages[0].columns, 2);
        assert_eq!(cfg.pages[0].widgets.len(), 1);
        assert_eq!(cfg.pages[0].widgets[0].col_span, 1.0);
        assert_eq!(cfg.pages[0].widgets[0].row_span, 1.0);
    }

    #[test]
    fn validates_widget_spans() {
        let mut cfg = LayoutConfig::default();
        cfg.pages[0].widgets[0].col_span = 0.5;
        cfg.pages[0].widgets[0].row_span = 1.5;
        assert!(validate_layout(&cfg).is_ok());
        cfg.pages[0].widgets[0].col_span = 0.3;
        assert!(validate_layout(&cfg).is_err());
        cfg.pages[0].widgets[0].col_span = 0.0;
        assert!(validate_layout(&cfg).is_err());
        cfg.pages[0].widgets[0].col_span = 7.0;
        assert!(validate_layout(&cfg).is_err());
    }

    #[test]
    fn validates_sequence_step_payloads() {
        let ok = r#"[{"action":"hotkey","payload":"ctrl+shift+m","delay_ms":100},{"action":"power_action","payload":"lock","delay_ms":0}]"#;
        assert!(validate_sequence(ok).is_ok());

        let bad_app = r#"[{"action":"launch_app","payload":"cmd.exe /c whoami","delay_ms":0}]"#;
        assert!(validate_sequence(bad_app).is_err());

        let bad_power = r#"[{"action":"power_action","payload":"nuke","delay_ms":0}]"#;
        assert!(validate_sequence(bad_power).is_err());

        let nested = r#"[{"action":"sequence","payload":"[]","delay_ms":0}]"#;
        assert!(validate_sequence(nested).is_err());

        let unknown = r#"[{"action":"play_pause_typo","payload":"","delay_ms":0}]"#;
        assert!(validate_sequence(unknown).is_err());

        let trimmed = r#"[{"action":" hotkey ","payload":"ctrl+m","delay_ms":0}]"#;
        assert_eq!(validate_sequence(trimmed).unwrap()[0].action, "hotkey");
    }

    #[test]
    fn rejects_duplicate_page_and_widget_ids() {
        let mut cfg = LayoutConfig::default();
        cfg.pages[1].id = cfg.pages[0].id.clone();
        assert!(validate_layout(&cfg).is_err());

        let mut cfg = LayoutConfig::default();
        cfg.pages[0].widgets[1].id = cfg.pages[0].widgets[0].id.clone();
        assert!(validate_layout(&cfg).is_err());
    }

    #[test]
    fn validates_stopwatch_and_weather_widgets() {
        let mut cfg = LayoutConfig::default();
        cfg.pages[0].widgets[0].kind = WidgetKind::Stopwatch;
        cfg.pages[0].widgets[0].payload.clear();
        assert!(validate_layout(&cfg).is_ok());

        cfg.pages[0].widgets[1].kind = WidgetKind::Weather;
        cfg.pages[0].widgets[1].payload = "Jakarta".into();
        assert!(validate_layout(&cfg).is_ok());

        cfg.pages[0].widgets[1].payload = "   ".into();
        assert!(validate_layout(&cfg).is_err());
    }

    #[test]
    fn recovers_corrupt_layout_without_overwriting_backup() {
        let dir = std::env::temp_dir().join(format!("remotedeck-layout-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("layout.json");
        let bak = path.with_extension("json.bak");
        let good_cfg = LayoutConfig::default();
        let good_raw = serde_json::to_string_pretty(&good_cfg).unwrap();
        fs::write(&path, "{ broken").unwrap();
        fs::write(&bak, &good_raw).unwrap();

        let loaded = load_layout(&path);
        assert_eq!(loaded, good_cfg);
        assert_eq!(fs::read_to_string(&bak).unwrap(), good_raw);
        assert_eq!(
            parse_layout_json(&fs::read_to_string(&path).unwrap()).unwrap(),
            loaded
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
