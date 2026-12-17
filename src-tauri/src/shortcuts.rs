use std::collections::HashMap;

use serde_json::{json, Value};
use tauri::{AppHandle, Emitter};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

const HOTKEYS: &[(&str, &[&str])] = &[
    ("toggle", &["Control+Alt+Space", "Control+Alt+P", "Control+Alt+Home"]),
    ("next", &["Control+Alt+Right"]),
    ("prev", &["Control+Alt+Left"]),
    ("volup", &["Control+Alt+Up"]),
    ("voldown", &["Control+Alt+Down"]),
];

pub fn set_global_keys(app: &AppHandle, on: bool) -> Value {
    let gs = app.global_shortcut();
    let _ = gs.unregister_all();

    let mut got: HashMap<&str, Option<&str>> = HashMap::new();
    for (cmd, _) in HOTKEYS {
        got.insert(cmd, None);
    }
    if !on {
        return json!(got);
    }

    for (cmd, candidates) in HOTKEYS {
        for &accel in *candidates {
            let cmd_name = (*cmd).to_string();
            let res = gs.on_shortcut(accel, move |app_h, _sc, ev| {
                if ev.state == ShortcutState::Pressed {
                    let _ = app_h.emit("thumb-cmd", &cmd_name);
                }
            });
            if res.is_ok() {
                got.insert(cmd, Some(accel));
                break;
            }
        }
    }

    json!(got)
}
