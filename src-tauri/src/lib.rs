use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
struct NotionConfig {
    enabled: bool,
    notion_token: String,
    database_id: String,
    /// Always the real Notion, and never read from the config file: only the
    /// tests swap it, for a stand-in server on this machine.
    #[serde(skip, default = "notion_api")]
    api_base: String,
}

fn notion_api() -> String {
    "https://api.notion.com/v1".into()
}

/// ~/Library/Application Support/<bundle identifier> — where the installed app
/// keeps its own files. An app opened from Finder runs with `/` as its working
/// directory, so nothing relative to the project can be relied on there.
fn app_support_dir() -> Option<std::path::PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(
        std::path::PathBuf::from(home)
            .join("Library/Application Support/com.lucy.typewritertracker"),
    )
}

fn load_config() -> Option<NotionConfig> {
    // Application Support first: it's the only place the installed app can find,
    // and checking it first means the app and `npm run dev` share one config.
    // The project-relative paths remain as a fallback for development.
    let mut candidates: Vec<std::path::PathBuf> = Vec::new();
    if let Some(dir) = app_support_dir() {
        candidates.push(dir.join("notion_config.json"));
    }
    candidates.push(std::path::PathBuf::from("notion_config.json"));
    candidates.push(std::path::PathBuf::from("src-tauri/notion_config.json"));
    // Also look next to the running executable (installed app).
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("notion_config.json"));
            candidates.push(dir.join("resources").join("notion_config.json"));
        }
    }
    for path in candidates.iter() {
        match std::fs::read_to_string(path) {
            Ok(text) => match serde_json::from_str::<NotionConfig>(&text) {
                Ok(cfg) => {
                    println!("[notion] loaded config from {:?}", path);
                    return Some(cfg);
                }
                Err(e) => println!("[notion] config at {:?} is invalid JSON: {}", path, e),
            },
            Err(_) => { /* not at this path, keep looking */ }
        }
    }
    println!("[notion] no config file found in any known location");
    println!("[notion] current dir: {:?}", std::env::current_dir());
    None
}

/// Config that is present, enabled and has a real-looking token.
fn ready_config() -> Result<NotionConfig, String> {
    let cfg = load_config().ok_or_else(|| "no config".to_string())?;
    if !cfg.enabled {
        return Err("disabled".into());
    }
    if cfg.notion_token.is_empty() || cfg.notion_token.to_lowercase().starts_with("paste_") {
        return Err("token not set".into());
    }
    Ok(cfg)
}

fn client() -> reqwest::Client {
    // Without a limit, a request caught by the connection dropping can hang for
    // good, and every later sync would wait behind it.
    reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .unwrap_or_default()
}

/// Send one request to the Notion API and return the parsed JSON body.
async fn notion_call(
    cfg: &NotionConfig,
    method: reqwest::Method,
    url: &str,
    body: Option<Value>,
) -> Result<Value, String> {
    let mut req = client()
        .request(method, url)
        .header("Authorization", format!("Bearer {}", cfg.notion_token))
        .header("Notion-Version", "2022-06-28")
        .header("Content-Type", "application/json");
    if let Some(b) = body {
        req = req.json(&b);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| format!("request failed: {}", e))?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        println!("[notion] ERROR {}: {}", status, text);
        return Err(format!("notion error {}: {}", status, text));
    }
    serde_json::from_str::<Value>(&text).map_err(|e| format!("bad json from notion: {}", e))
}

fn db_url(cfg: &NotionConfig) -> String {
    format!("{}/databases/{}", cfg.api_base, cfg.database_id)
}

/// Build the `properties` payload shared by page create and page update.
fn page_properties(
    text: &str,
    topic: &Option<String>,
    done: bool,
    completed: &Option<String>,
    added: &Option<String>,
) -> Value {
    let mut props = json!({
        "Name": { "title": [ { "text": { "content": text } } ] },
        "Done": { "checkbox": done },
    });
    // Only ever written when the widget knows the date; never blanked, so a
    // value already in the table survives an edit that doesn't carry one.
    if let Some(iso) = added {
        if !iso.is_empty() {
            props["Added"] = json!({ "date": { "start": iso } });
        }
    }
    // A named select option is created in the database automatically by Notion;
    // null clears the topic.
    props["Topic"] = match topic {
        Some(t) if !t.trim().is_empty() => json!({ "select": { "name": t.trim() } }),
        _ => json!({ "select": Value::Null }),
    };
    props["Completed"] = match completed {
        Some(iso) if !iso.is_empty() => json!({ "date": { "start": iso } }),
        _ => json!({ "date": Value::Null }),
    };
    props
}

fn plain_title(page: &Value, prop: &str) -> String {
    page["properties"][prop]["title"]
        .as_array()
        .map(|parts| {
            parts
                .iter()
                .filter_map(|p| p["plain_text"].as_str())
                .collect::<String>()
        })
        .unwrap_or_default()
}

/// The columns the widget writes to that a table doesn't have yet. Notion
/// rejects a row that mentions a column it doesn't know, so every property in
/// `page_properties` (bar the built-in title) has to be listed here.
fn missing_columns(props: &Value) -> serde_json::Map<String, Value> {
    [
        ("Topic", json!({ "select": { "options": [] } })),
        ("Done", json!({ "checkbox": {} })),
        ("Added", json!({ "date": {} })),
        ("Completed", json!({ "date": {} })),
    ]
    .into_iter()
    .filter(|(name, _)| props.get(*name).is_none())
    .map(|(name, kind)| (name.to_string(), kind))
    .collect()
}

/// Make sure the database has every column the widget needs, then mark any pre-existing row that has a `Completed` date as
/// done, so old history does not come back as an active task.
#[tauri::command]
async fn notion_ensure_schema(backfill: Option<bool>) -> Result<Value, String> {
    ensure_schema(&ready_config()?, backfill.unwrap_or(false)).await
}

async fn ensure_schema(cfg: &NotionConfig, backfill: bool) -> Result<Value, String> {
    let db = notion_call(cfg, reqwest::Method::GET, &db_url(cfg), None).await?;

    let missing = missing_columns(&db["properties"]);
    let db = if missing.is_empty() {
        db
    } else {
        println!("[notion] adding missing properties: {:?}", missing.keys().collect::<Vec<_>>());
        notion_call(
            cfg,
            reqwest::Method::PATCH,
            &db_url(cfg),
            Some(json!({ "properties": Value::Object(missing) })),
        )
        .await?
    };

    let topics: Vec<String> = db["properties"]["Topic"]["select"]["options"]
        .as_array()
        .map(|opts| {
            opts.iter()
                .filter_map(|o| o["name"].as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();

    // One-time migration for rows written by the old one-way sync, which left a
    // Completed date but no tick. This must NOT run routinely: un-ticking Done
    // in Notion leaves the date behind, so a repeat pass would keep re-closing
    // any task reopened there. The widget asks for it once and then never again.
    let mut backfilled = 0usize;
    if backfill {
        let pages = query_all_pages(cfg).await?;
        for page in pages.iter() {
            let has_date = page["properties"]["Completed"]["date"].is_object();
            let ticked = page["properties"]["Done"]["checkbox"].as_bool().unwrap_or(false);
            if has_date && !ticked {
                if let Some(id) = page["id"].as_str() {
                    let url = format!("{}/pages/{}", cfg.api_base, id);
                    notion_call(
                        cfg,
                        reqwest::Method::PATCH,
                        &url,
                        Some(json!({ "properties": { "Done": { "checkbox": true } } })),
                    )
                    .await?;
                    backfilled += 1;
                }
            }
        }
        println!("[notion] one-time backfill ticked Done on {} rows", backfilled);
    }

    Ok(json!({ "ok": true, "topics": topics, "backfilled": backfilled }))
}

async fn query_all_pages(cfg: &NotionConfig) -> Result<Vec<Value>, String> {
    let url = format!("{}/databases/{}/query", cfg.api_base, cfg.database_id);
    let mut out: Vec<Value> = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let mut body = json!({ "page_size": 100 });
        if let Some(c) = &cursor {
            body["start_cursor"] = json!(c);
        }
        let page = notion_call(cfg, reqwest::Method::POST, &url, Some(body)).await?;
        if let Some(results) = page["results"].as_array() {
            out.extend(results.iter().cloned());
        }
        if page["has_more"].as_bool().unwrap_or(false) {
            cursor = page["next_cursor"].as_str().map(String::from);
            if cursor.is_none() {
                break;
            }
        } else {
            break;
        }
    }
    Ok(out)
}

/// Every non-archived row, flattened into the shape the widget works with.
#[tauri::command]
async fn notion_list_tasks() -> Result<Value, String> {
    list_tasks(&ready_config()?).await
}

async fn list_tasks(cfg: &NotionConfig) -> Result<Value, String> {
    // Report the Topic column's options alongside the rows, so a topic added or
    // removed in Notion reaches the widget on the next poll rather than waiting
    // for a restart.
    let topics = option_names(&topic_options(cfg).await?);
    let pages = query_all_pages(cfg).await?;
    let tasks: Vec<Value> = pages
        .iter()
        .filter(|p| !p["archived"].as_bool().unwrap_or(false))
        .map(|p| {
            json!({
                "notionId": p["id"].as_str().unwrap_or_default(),
                "text": plain_title(p, "Name"),
                "topic": p["properties"]["Topic"]["select"]["name"].as_str(),
                "done": p["properties"]["Done"]["checkbox"].as_bool().unwrap_or(false),
                "completed": p["properties"]["Completed"]["date"]["start"].as_str(),
                // Fall back to when the row itself appeared in Notion, so rows
                // predating the Added column still report a sensible date.
                "added": p["properties"]["Added"]["date"]["start"]
                    .as_str()
                    .or_else(|| p["created_time"].as_str()),
                "lastEdited": p["last_edited_time"].as_str().unwrap_or_default(),
            })
        })
        .collect();
    Ok(json!({ "tasks": tasks, "topics": topics }))
}

#[tauri::command]
async fn notion_create_task(
    text: String,
    topic: Option<String>,
    done: bool,
    completed: Option<String>,
    added: Option<String>,
) -> Result<Value, String> {
    let cfg = ready_config()?;
    let body = json!({
        "parent": { "database_id": cfg.database_id },
        "properties": page_properties(&text, &topic, done, &completed, &added),
    });
    let page = notion_call(
        &cfg,
        reqwest::Method::POST,
        &format!("{}/pages", cfg.api_base),
        Some(body),
    )
    .await?;
    Ok(json!({
        "notionId": page["id"].as_str().unwrap_or_default(),
        "lastEdited": page["last_edited_time"].as_str().unwrap_or_default(),
    }))
}

#[tauri::command]
async fn notion_update_task(
    page_id: String,
    text: String,
    topic: Option<String>,
    done: bool,
    completed: Option<String>,
    added: Option<String>,
) -> Result<Value, String> {
    let cfg = ready_config()?;
    let url = format!("{}/pages/{}", cfg.api_base, page_id);
    let page = notion_call(
        &cfg,
        reqwest::Method::PATCH,
        &url,
        Some(json!({ "properties": page_properties(&text, &topic, done, &completed, &added) })),
    )
    .await?;
    Ok(json!({ "lastEdited": page["last_edited_time"].as_str().unwrap_or_default() }))
}

async fn topic_options(cfg: &NotionConfig) -> Result<Vec<Value>, String> {
    let db = notion_call(cfg, reqwest::Method::GET, &db_url(cfg), None).await?;
    Ok(db["properties"]["Topic"]["select"]["options"]
        .as_array()
        .cloned()
        .unwrap_or_default())
}

fn option_names(options: &[Value]) -> Vec<String> {
    options
        .iter()
        .filter_map(|o| o["name"].as_str().map(String::from))
        .collect()
}

/// Notion matches options by id, so sending id + name is enough to rename one
/// in place; anything left out of the list is removed from the column.
fn slim_options(options: &[Value]) -> Vec<Value> {
    options
        .iter()
        .map(|o| {
            let mut m = serde_json::Map::new();
            if let Some(id) = o["id"].as_str() {
                m.insert("id".into(), json!(id));
            }
            if let Some(n) = o["name"].as_str() {
                m.insert("name".into(), json!(n));
            }
            Value::Object(m)
        })
        .collect()
}

async fn put_topic_options(cfg: &NotionConfig, options: Vec<Value>) -> Result<Vec<String>, String> {
    let db = notion_call(
        cfg,
        reqwest::Method::PATCH,
        &db_url(cfg),
        Some(json!({ "properties": { "Topic": { "select": { "options": options } } } })),
    )
    .await?;
    Ok(option_names(
        db["properties"]["Topic"]["select"]["options"]
            .as_array()
            .unwrap_or(&vec![]),
    ))
}

/// Register a topic in the column before any task uses it, so a topic invented
/// in the widget is immediately real in Notion and survives a restart.
#[tauri::command]
async fn notion_add_topic(name: String) -> Result<Value, String> {
    let cfg = ready_config()?;
    let options = topic_options(&cfg).await?;
    let target = name.trim();
    let exists = options.iter().any(|o| {
        o["name"]
            .as_str()
            .map(|n| n.eq_ignore_ascii_case(target))
            .unwrap_or(false)
    });
    if exists || target.is_empty() {
        return Ok(json!({ "topics": option_names(&options) }));
    }
    let mut next = slim_options(&options);
    next.push(json!({ "name": target }));
    let names = put_topic_options(&cfg, next).await?;
    println!("[notion] added topic {:?}", target);
    Ok(json!({ "topics": names }))
}

fn option_named(o: &Value, name: &str) -> bool {
    o["name"]
        .as_str()
        .map(|n| n.eq_ignore_ascii_case(name) || n == name)
        .unwrap_or(false)
}

async fn set_page_topic(cfg: &NotionConfig, page_id: &str, topic: Option<&str>) -> Result<(), String> {
    let url = format!("{}/pages/{}", cfg.api_base, page_id);
    let value = match topic {
        Some(t) => json!({ "select": { "name": t } }),
        None => json!({ "select": Value::Null }),
    };
    notion_call(
        cfg,
        reqwest::Method::PATCH,
        &url,
        Some(json!({ "properties": { "Topic": value } })),
    )
    .await?;
    Ok(())
}

/// Retire an option from the column once nothing points at it any more.
async fn drop_topic_option(cfg: &NotionConfig, name: &str) -> Result<Vec<String>, String> {
    let options = topic_options(cfg).await?;
    let kept: Vec<Value> = options
        .iter()
        .filter(|o| !option_named(o, name))
        .cloned()
        .collect();
    if kept.len() == options.len() {
        return Ok(option_names(&options));
    }
    put_topic_options(cfg, slim_options(&kept)).await
}

/// Point every row carrying topic `from` at `to` instead; returns how many moved.
async fn move_rows(cfg: &NotionConfig, from: &str, to: &str) -> Result<usize, String> {
    let pages = query_all_pages(cfg).await?;
    let mut moved = 0usize;
    for page in pages.iter() {
        if page["archived"].as_bool().unwrap_or(false) {
            continue;
        }
        let current = page["properties"]["Topic"]["select"]["name"]
            .as_str()
            .unwrap_or("");
        if !current.is_empty() && (current.eq_ignore_ascii_case(from) || current == from) {
            if let Some(id) = page["id"].as_str() {
                set_page_topic(cfg, id, Some(to)).await?;
                moved += 1;
            }
        }
    }
    Ok(moved)
}

/// Rename a topic. Notion silently ignores renaming a select option in place,
/// so the rows have to be moved onto the new option one by one (Notion creates
/// it on first use) before the old option is retired.
#[tauri::command]
async fn notion_rename_topic(old_name: String, new_name: String) -> Result<Value, String> {
    let cfg = ready_config()?;
    let old = old_name.trim().to_string();
    let new = new_name.trim().to_string();
    if old.is_empty() || new.is_empty() {
        return Err("empty topic name".into());
    }

    // A change of capitalisation alone ("work" -> "Work") can't go straight
    // through. Notion matches option names without regard to case, so moving the
    // rows onto "Work" just lands them back on the existing "work" option, and
    // retiring "work" afterwards would then take their topic with it. Going via a
    // temporary option makes sure the old one is genuinely gone first.
    let case_only = old.to_lowercase() == new.to_lowercase();
    let mut moved;
    if case_only {
        let tmp = format!("{}~renaming", old);
        moved = move_rows(&cfg, &old, &tmp).await?;
        drop_topic_option(&cfg, &old).await?;
        moved = moved.max(move_rows(&cfg, &tmp, &new).await?);
        drop_topic_option(&cfg, &tmp).await?;
    } else {
        moved = move_rows(&cfg, &old, &new).await?;
    }

    // An unused topic has no row to carry it onto the new option, so add it.
    let options = topic_options(&cfg).await?;
    if !options.iter().any(|o| option_named(o, &new)) {
        let mut next = slim_options(&options);
        next.push(json!({ "name": new }));
        put_topic_options(&cfg, next).await?;
    }

    // For a case-only change the old option was already retired above, and it
    // matches the new name too, so retiring it again would remove the new one.
    let names = if case_only {
        option_names(&topic_options(&cfg).await?)
    } else {
        drop_topic_option(&cfg, &old).await?
    };
    println!("[notion] renamed topic {:?} -> {:?} across {} rows", old, new, moved);
    Ok(json!({ "topics": names, "moved": moved }))
}

/// Delete a topic: clear it off every row that carries it, then retire the
/// option so it stops being offered.
#[tauri::command]
async fn notion_delete_topic(name: String) -> Result<Value, String> {
    let cfg = ready_config()?;
    let target = name.trim().to_string();
    if target.is_empty() {
        return Err("empty topic name".into());
    }

    let pages = query_all_pages(&cfg).await?;
    let mut cleared = 0usize;
    for page in pages.iter() {
        if page["archived"].as_bool().unwrap_or(false) {
            continue;
        }
        let current = page["properties"]["Topic"]["select"]["name"]
            .as_str()
            .unwrap_or("");
        if !current.is_empty() && (current.eq_ignore_ascii_case(&target) || current == target) {
            if let Some(id) = page["id"].as_str() {
                set_page_topic(&cfg, id, None).await?;
                cleared += 1;
            }
        }
    }

    let names = drop_topic_option(&cfg, &target).await?;
    println!("[notion] deleted topic {:?}, cleared {} rows", target, cleared);
    Ok(json!({ "topics": names, "cleared": cleared }))
}

/// Deleting a task in the widget archives the Notion row (Notion's own "delete",
/// recoverable from its trash) rather than destroying it.
#[tauri::command]
async fn notion_archive_task(page_id: String) -> Result<Value, String> {
    let cfg = ready_config()?;
    let url = format!("{}/pages/{}", cfg.api_base, page_id);
    notion_call(&cfg, reqwest::Method::PATCH, &url, Some(json!({ "archived": true }))).await?;
    Ok(json!({ "ok": true }))
}

/// One-time hand-over of the widget's saved state from the development build.
/// The installed app runs under a different WebView origin, so it can't read
/// that storage itself; instead the state is written to import-state.json and
/// picked up here on first launch. The file is renamed as it's read, so it can
/// never be applied twice.
#[tauri::command]
fn take_imported_state() -> Option<Value> {
    let path = app_support_dir()?.join("import-state.json");
    let text = std::fs::read_to_string(&path).ok()?;
    let state: Value = serde_json::from_str(&text).ok()?;
    let _ = std::fs::rename(&path, path.with_extension("json.imported"));
    println!("[import] took saved state from {:?}", path);
    Some(state)
}

/// Show the transparent typewriter in the Dock while the app is running.
///
/// macOS 26 boxes any non-square *bundle* icon in a grey tile — that's what
/// Finder, Launchpad and Spotlight show, and nothing in the .icns can change it.
/// But an icon an app sets on itself at runtime is drawn exactly as given. The
/// Record Player widget does the same thing through Electron's app.dock.setIcon.
#[cfg(target_os = "macos")]
fn set_dock_icon() {
    use objc2::{AnyThread, MainThreadMarker};
    use objc2_app_kit::{NSApplication, NSImage};
    use objc2_foundation::NSData;

    // AppKit only accepts this from the main thread, which is where setup runs.
    let Some(mtm) = MainThreadMarker::new() else { return };
    let data = NSData::with_bytes(include_bytes!("../icons/dock.png"));
    let Some(image) = NSImage::initWithData(NSImage::alloc(), &data) else { return };
    let app = NSApplication::sharedApplication(mtm);
    unsafe { app.setApplicationIconImage(Some(&image)) };
}

// ---- sounds ----
// The typing clicks and the win jingle are played natively, not through the
// web view. WKWebView's audio pipeline can die for good after idling, sleep or
// an output-device change: every new Web Audio context then reports "running"
// yet stays silent until the app restarts. The page still synthesises each
// sound (once, offline, at startup) and hands the WAV bytes over here; every
// play then makes a fresh NSSound, which opens the current output device anew,
// so there is no long-lived audio connection left to go stale.
static SOUNDS: std::sync::Mutex<Option<std::collections::HashMap<String, Vec<std::sync::Arc<Vec<u8>>>>>> =
    std::sync::Mutex::new(None);

#[tauri::command]
fn register_sounds(sounds: std::collections::HashMap<String, Vec<Vec<u8>>>) -> usize {
    let n = sounds.values().map(|v| v.len()).sum();
    let map = sounds
        .into_iter()
        .map(|(k, v)| (k, v.into_iter().map(std::sync::Arc::new).collect()))
        .collect();
    *SOUNDS.lock().unwrap() = Some(map);
    n
}

#[tauri::command]
fn play_sound(app: tauri::AppHandle, name: String, variant: usize) -> Result<(), String> {
    let bytes = {
        let guard = SOUNDS.lock().unwrap();
        let set = guard.as_ref().and_then(|m| m.get(&name)).ok_or("sound not registered")?;
        if set.is_empty() {
            return Err("sound has no variants".into());
        }
        set[variant % set.len()].clone()
    };
    #[cfg(target_os = "macos")]
    {
        // Sync commands already run on the main thread; hop there if not.
        if objc2::MainThreadMarker::new().is_some() {
            return native_sound::play(&bytes);
        }
        app.run_on_main_thread(move || {
            let _ = native_sound::play(&bytes);
        })
        .map_err(|e| e.to_string())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app, bytes);
        Err("native sound is macOS-only".into())
    }
}

#[cfg(target_os = "macos")]
mod native_sound {
    use objc2::{rc::Retained, AnyThread};
    use objc2_app_kit::NSSound;
    use objc2_foundation::NSData;
    use std::{cell::RefCell, collections::VecDeque};

    thread_local! {
        // NSSound plays asynchronously, so keep each one alive until it's done.
        static LIVE: RefCell<VecDeque<Retained<NSSound>>> = RefCell::new(VecDeque::new());
    }

    pub fn play(wav: &[u8]) -> Result<(), String> {
        let data = NSData::with_bytes(wav);
        let sound = NSSound::initWithData(NSSound::alloc(), &data).ok_or("could not decode sound")?;
        let started = sound.play();
        LIVE.with(|live| {
            let mut live = live.borrow_mut();
            live.retain(|s| s.isPlaying());
            live.push_back(sound);
            while live.len() > 64 {
                live.pop_front();
            }
        });
        if started { Ok(()) } else { Err("NSSound refused to play".into()) }
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            notion_ensure_schema,
            notion_list_tasks,
            notion_create_task,
            notion_update_task,
            notion_archive_task,
            notion_add_topic,
            notion_rename_topic,
            notion_delete_topic,
            take_imported_state,
            register_sounds,
            play_sound
        ])
        .setup(|_app| {
            #[cfg(target_os = "macos")]
            set_dock_icon();
            // No macOS vibrancy: applying it painted opaque dark on this OS.
            // The window uses transparent:true + macOSPrivateApi:true instead.
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running the Typewriter Tracker");
}

#[cfg(test)]
mod live_tests {
    use super::*;

    async fn make_row(cfg: &NotionConfig, title: &str, topic: &str) -> Result<String, String> {
        let page = notion_call(
            cfg,
            reqwest::Method::POST,
            &format!("{}/pages", cfg.api_base),
            Some(json!({
                "parent": { "database_id": cfg.database_id },
                "properties": page_properties(title, &Some(topic.to_string()), true, &None, &None),
            })),
        )
        .await?;
        Ok(page["id"].as_str().unwrap_or_default().to_string())
    }

    async fn topic_of(cfg: &NotionConfig, id: &str) -> Result<String, String> {
        let url = format!("{}/pages/{}", cfg.api_base, id);
        let page = notion_call(cfg, reqwest::Method::GET, &url, None).await?;
        Ok(page["properties"]["Topic"]["select"]["name"]
            .as_str()
            .unwrap_or("<none>")
            .to_string())
    }

    /// Talks to the REAL Notion table in notion_config.json, so it is opt-in:
    ///   cargo test live_rename -- --ignored --nocapture
    /// Everything it makes is named "zz…" and is archived/dropped again at the end.
    #[test]
    #[ignore]
    fn live_rename() {
        tauri::async_runtime::block_on(async {
            let cfg = ready_config().expect("notion config");
            let mut ids: Vec<String> = Vec::new();

            let outcome: Result<Vec<String>, String> = async {
                let mut seen = Vec::new();
                // --- case-only change, with rows on the topic
                ids.push(make_row(&cfg, "zz probe 1", "zzcase").await?);
                ids.push(make_row(&cfg, "zz probe 2", "zzcase").await?);
                let r = notion_rename_topic("zzcase".into(), "ZZCase".into()).await?;
                seen.push(format!("case-only moved={}", r["moved"]));
                seen.push(format!("case-only options={}", r["topics"]));
                seen.push(format!("row1 now={}", topic_of(&cfg, &ids[0]).await?));
                seen.push(format!("row2 now={}", topic_of(&cfg, &ids[1]).await?));

                // --- ordinary rename of the same topic
                let r = notion_rename_topic("ZZCase".into(), "zzother".into()).await?;
                seen.push(format!("plain moved={}", r["moved"]));
                seen.push(format!("row1 now={}", topic_of(&cfg, &ids[0]).await?));

                // --- case-only change on a topic nothing uses
                notion_add_topic("zzempty".into()).await?;
                let r = notion_rename_topic("zzempty".into(), "ZZEmpty".into()).await?;
                seen.push(format!("empty options={}", r["topics"]));
                Ok(seen)
            }
            .await;

            // clean up regardless of how the steps went
            for id in ids.iter() {
                let url = format!("{}/pages/{}", cfg.api_base, id);
                let _ = notion_call(&cfg, reqwest::Method::PATCH, &url, Some(json!({ "archived": true }))).await;
            }
            for t in ["zzcase", "ZZCase", "zzcase~renaming", "zzother", "zzempty", "ZZEmpty"] {
                let _ = drop_topic_option(&cfg, t).await;
            }

            match outcome {
                Ok(seen) => { for line in seen { println!("  {}", line); } }
                Err(e) => panic!("live rename failed: {}", e),
            }
        });
    }
}

#[cfg(all(test, target_os = "macos"))]
mod sound_tests {
    #[test]
    fn nssound_plays_a_16bit_mono_wav() {
        let rate = 44100u32;
        let samples: Vec<i16> = (0..rate / 20)
            .map(|i| ((i as f32 * 0.06).sin() * 3000.0) as i16)
            .collect();
        let mut wav = Vec::new();
        let data_len = (samples.len() * 2) as u32;
        wav.extend(b"RIFF"); wav.extend((36 + data_len).to_le_bytes()); wav.extend(b"WAVEfmt ");
        wav.extend(16u32.to_le_bytes()); wav.extend(1u16.to_le_bytes()); wav.extend(1u16.to_le_bytes());
        wav.extend(rate.to_le_bytes()); wav.extend((rate * 2).to_le_bytes());
        wav.extend(2u16.to_le_bytes()); wav.extend(16u16.to_le_bytes());
        wav.extend(b"data"); wav.extend(data_len.to_le_bytes());
        for s in samples { wav.extend(s.to_le_bytes()); }
        super::native_sound::play(&wav).expect("NSSound should decode and start the WAV");
    }
}

/// The sync commands against a stand-in Notion on this machine. Like the real
/// one, it turns away rows that mention a column the table doesn't have.
#[cfg(test)]
mod notion_tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;

    /// Serves one table with the given columns until the test process ends.
    fn fake_notion(columns: Value, rows: Vec<Value>) -> NotionConfig {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let api_base = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let mut columns = columns;
            let mut rows = rows;
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut first = String::new();
                reader.read_line(&mut first).unwrap();
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if line.trim().is_empty() {
                        break;
                    }
                    if let Some(v) = line.to_lowercase().strip_prefix("content-length:") {
                        length = v.trim().parse().unwrap();
                    }
                }
                let mut raw = vec![0; length];
                reader.read_exact(&mut raw).unwrap();
                let body: Value = serde_json::from_slice(&raw).unwrap_or(Value::Null);
                let mut words = first.split_whitespace();
                let (method, path) = (words.next().unwrap(), words.next().unwrap());

                let unknown = body["properties"].as_object().and_then(|sent| {
                    sent.keys().find(|k| columns.get(k.as_str()).is_none()).cloned()
                });
                let (status, reply) = if path.ends_with("/query") {
                    ("200 OK", json!({ "results": rows, "has_more": false }))
                } else if path.starts_with("/databases/") {
                    if method == "PATCH" {
                        for (name, kind) in body["properties"].as_object().unwrap() {
                            columns[name] = kind.clone();
                        }
                    }
                    ("200 OK", json!({ "properties": columns }))
                } else if let Some(name) = unknown {
                    ("400 Bad Request", json!({ "message": format!("{} is not a property that exists.", name) }))
                } else if method == "POST" {
                    let row = json!({ "id": format!("row{}", rows.len() + 1), "last_edited_time": "2026-01-01T00:00:00.000Z",
                                      "properties": body["properties"] });
                    rows.push(row.clone());
                    ("200 OK", row)
                } else {
                    let id = path.rsplit('/').next().unwrap();
                    let row = rows.iter_mut().find(|r| r["id"] == id).unwrap();
                    for (name, value) in body["properties"].as_object().unwrap() {
                        row["properties"][name] = value.clone();
                    }
                    ("200 OK", row.clone())
                };
                let reply = reply.to_string();
                write!(stream, "HTTP/1.1 {}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}", status, reply.len(), reply).unwrap();
            }
        });
        NotionConfig { enabled: true, notion_token: "test".into(), database_id: "table".into(), api_base }
    }

    async fn add_row(cfg: &NotionConfig) -> Result<Value, String> {
        let props = page_properties("water the plants", &Some("home".into()), false, &None, &Some("2026-01-01".into()));
        let body = json!({ "parent": { "database_id": cfg.database_id }, "properties": props });
        notion_call(cfg, reqwest::Method::POST, &format!("{}/pages", cfg.api_base), Some(body)).await
    }

    /// A table straight out of Notion has only its title column.
    fn new_table() -> Value {
        json!({ "Name": { "title": {} } })
    }

    #[test]
    fn a_brand_new_table_accepts_tasks_after_setup() {
        tauri::async_runtime::block_on(async {
            let cfg = fake_notion(new_table(), vec![]);
            assert!(add_row(&cfg).await.is_err(), "the stand-in should refuse unknown columns");
            ensure_schema(&cfg, true).await.unwrap();
            add_row(&cfg).await.unwrap();
            let listed = list_tasks(&cfg).await.unwrap();
            assert_eq!(listed["tasks"][0]["topic"], "home");
            assert_eq!(listed["tasks"][0]["done"], false);
        });
    }

    #[test]
    fn setup_covers_every_column_a_task_writes() {
        let mut have = new_table();
        for (name, kind) in missing_columns(&have.clone()) {
            have[name] = kind;
        }
        let written = page_properties("x", &None, true, &None, &Some("2026-01-01".into()));
        for name in written.as_object().unwrap().keys() {
            assert!(have.get(name).is_some(), "setup never adds {}", name);
        }
        assert!(missing_columns(&have).is_empty(), "a complete table is left alone");
    }

    #[test]
    fn backfill_ticks_only_rows_with_a_completed_date() {
        tauri::async_runtime::block_on(async {
            let row = |id: &str, date: Value| json!({ "id": id, "properties": {
                "Done": { "checkbox": false }, "Completed": { "date": date } } });
            let mut columns = new_table();
            for (name, kind) in missing_columns(&columns.clone()) {
                columns[name] = kind;
            }
            let rows = vec![row("old", json!({ "start": "2026-01-01" })), row("open", Value::Null)];
            let cfg = fake_notion(columns, rows);
            assert_eq!(ensure_schema(&cfg, false).await.unwrap()["backfilled"], 0);
            assert_eq!(ensure_schema(&cfg, true).await.unwrap()["backfilled"], 1);
            let listed = list_tasks(&cfg).await.unwrap();
            assert_eq!(listed["tasks"][0]["done"], true);
            assert_eq!(listed["tasks"][1]["done"], false);
        });
    }

    #[test]
    fn the_config_file_cannot_redirect_the_token() {
        let cfg: NotionConfig = serde_json::from_str(
            r#"{"enabled":true,"notion_token":"t","database_id":"d","api_base":"http://elsewhere"}"#,
        )
        .unwrap();
        assert_eq!(cfg.api_base, "https://api.notion.com/v1");
    }
}
