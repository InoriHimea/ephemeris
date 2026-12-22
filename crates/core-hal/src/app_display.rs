//! Per-app virtual display resolution for multi-display Android emulators.
//!
//! MuMu 12 (V5/V6 "app window" / background keep-alive mode) runs each game on its own virtual
//! Android display (`mumuscreen00N`) while `nemu_ipc` display `0` and a plain `adb screencap` /
//! `adb input` only ever see the launcher. Live probe on a real MuMu 12 instance:
//!
//! | Android display | physical device (`dumpsys display`) | foreground app            |
//! |-----------------|--------------------------------------|---------------------------|
//! | 0               | built-in screen                      | launcher (Lawnchair)      |
//! | 2               | `mumuscreen001`                      | FGO `com.bilibili.fatego` |
//! | 3               | `mumuscreen002`                      | MementoMori               |
//!
//! The logical display id and the physical id are **different numberings** (`screencap -d` wants
//! the physical `local:<id>`, `input -d` wants the logical id), so the mapping must always be read
//! from `dumpsys display` and never guessed from the display number.

use crate::android_direct::run_adb_command;
use crate::driver::HalError;
use std::collections::HashMap;
use std::time::Duration;

/// Environment override: `off` / `0` disables auto-detection (always display 0); a positive
/// number forces that Android display id.
pub const DISPLAY_OVERRIDE_ENV: &str = "EPHEMERIS_MUMU_DISPLAY";

/// Package-name hint used to pick which virtual display holds the app a task wants to drive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AppDisplayHint {
    pub label: &'static str,
    /// Case-insensitive substrings matched against the foreground package of every display.
    pub package_substrings: &'static [&'static str],
}

impl AppDisplayHint {
    /// Fate/Grand Order (CN bilibili `com.bilibili.fatego`, JP/EN `com.aniplex.fategrandorder*`).
    pub const FGO: Self = Self {
        label: "FGO",
        package_substrings: &["fatego", "fategrandorder"],
    };
    /// MementoMori (`jp.boi.mementomori.android`).
    pub const MEMENTO_MORI: Self = Self {
        label: "MementoMori",
        package_substrings: &["mementomori"],
    };
    /// Princess Connect! Re:Dive TW (`tw.sonet.princessconnect`).
    pub const PCR_TW: Self = Self {
        label: "PrincessConnectTW",
        package_substrings: &["tw.sonet.princessconnect", "princessconnect"],
    };

    pub fn matches(&self, package: &str) -> bool {
        let lower = package.to_ascii_lowercase();
        self.package_substrings.iter().any(|s| lower.contains(s))
    }
}

/// A non-default Android display that currently hosts the wanted app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppDisplayTarget {
    /// Logical Android display id (`input -d <id>`).
    pub display_id: i32,
    /// Physical SurfaceFlinger display id (`screencap -d <id>`).
    pub physical_id: u64,
    /// Foreground package on that display.
    pub package: String,
}

/// Parses `dumpsys activity activities` into `(display_id, foreground_package)` pairs
/// (first resumed activity per display wins; displays without a resumed activity are omitted).
pub fn parse_resumed_packages(dump: &str) -> Vec<(i32, String)> {
    let mut out: Vec<(i32, String)> = Vec::new();
    let mut current: Option<i32> = None;
    for line in dump.lines() {
        let t = line.trim_start();
        if let Some(rest) = t.strip_prefix("Display #") {
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            current = digits.parse().ok();
            continue;
        }
        if !t.contains("ResumedActivity") {
            continue;
        }
        let Some(display) = current else { continue };
        let Some(pos) = t.find("ActivityRecord{") else {
            continue;
        };
        let body = &t[pos + "ActivityRecord{".len()..];
        let body = body.split('}').next().unwrap_or(body);
        let Some(component) = body.split_whitespace().find(|tok| tok.contains('/')) else {
            continue;
        };
        let package = component.split('/').next().unwrap_or("");
        if package.is_empty() || out.iter().any(|(id, _)| *id == display) {
            continue;
        }
        out.push((display, package.to_owned()));
    }
    out
}

/// Parses `dumpsys display` (`Logical Displays:` section) into logical id → physical id.
pub fn parse_display_physical_ids(dump: &str) -> HashMap<i32, u64> {
    let mut map = HashMap::new();
    let mut current: Option<i32> = None;
    for line in dump.lines() {
        let t = line.trim();
        if let Some(num) = t
            .strip_prefix("Display ")
            .and_then(|rest| rest.strip_suffix(':'))
        {
            if let Ok(n) = num.trim().parse::<i32>() {
                current = Some(n);
                continue;
            }
        }
        if let Some(rest) = t.strip_prefix("mPrimaryDisplayDevice=") {
            let (Some(id), Some(pos)) = (current, rest.find("local:")) else {
                continue;
            };
            let digits: String = rest[pos + "local:".len()..]
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if let Ok(phys) = digits.parse::<u64>() {
                map.insert(id, phys);
            }
        }
    }
    map
}

/// Parses `mTopFocusedDisplayId=<N>` or `mFocusedDisplayId=<N>` from `dumpsys activity activities`.
pub fn parse_focused_display_id(dump: &str) -> Option<i32> {
    for prefix in ["mTopFocusedDisplayId=", "mFocusedDisplayId="] {
        for line in dump.lines() {
            let t = line.trim();
            if let Some(rest) = t.strip_prefix(prefix) {
                let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
                if let Ok(id) = digits.parse::<i32>() {
                    return Some(id);
                }
            }
        }
    }
    None
}

/// Returns all displays whose foreground package matches `hint`, ordered by priority:
/// 1. display `0` (main screen) wins exclusively when present;
/// 2. otherwise the currently focused display (`focused_display_id`) comes first if it hosts `hint`;
/// 3. remaining matching displays follow in ascending display id order.
pub fn pick_display_candidates_for_hint(
    tops: &[(i32, String)],
    hint: &AppDisplayHint,
    focused_display_id: Option<i32>,
) -> Vec<(i32, String)> {
    let mut matches: Vec<(i32, String)> = tops
        .iter()
        .filter(|(_, pkg)| hint.matches(pkg))
        .cloned()
        .collect();
    if let Some(main) = matches.iter().find(|(id, _)| *id == 0).cloned() {
        return vec![main];
    }
    matches.sort_by_key(|(id, _)| *id);
    if let Some(fid) = focused_display_id {
        if let Some(pos) = matches.iter().position(|(id, _)| *id == fid) {
            let focused = matches.remove(pos);
            matches.insert(0, focused);
        }
    }
    matches
}

/// Picks the display whose foreground package matches `hint`, preferring display `0` when the
/// app is on the main screen.
pub fn pick_display_for_hint(
    tops: &[(i32, String)],
    hint: &AppDisplayHint,
) -> Option<(i32, String)> {
    pick_display_for_hint_with_focus(tops, hint, None)
}

/// Picks the top-priority display whose foreground package matches `hint`.
pub fn pick_display_for_hint_with_focus(
    tops: &[(i32, String)],
    hint: &AppDisplayHint,
    focused_display_id: Option<i32>,
) -> Option<(i32, String)> {
    pick_display_candidates_for_hint(tops, hint, focused_display_id)
        .into_iter()
        .next()
}

/// Resolves all non-default virtual displays hosting `hint`, ordered by priority (focused first).
///
/// Returns `Ok(vec![])` when the app is on the main display `0`, not running, or override disables
/// redirection. Returning all candidates allows `MuMu12Driver::bind_app_display` to prefer a live
/// `nemu_ipc`-backed display over a stale/ghost virtual display for the same package.
pub async fn resolve_app_display_candidates(
    serial: &str,
    hint: &AppDisplayHint,
) -> Result<Vec<AppDisplayTarget>, HalError> {
    let forced = std::env::var(DISPLAY_OVERRIDE_ENV)
        .ok()
        .map(|v| v.trim().to_ascii_lowercase());
    let forced_id = match forced.as_deref() {
        Some("off") | Some("0") => return Ok(Vec::new()),
        Some(v) => v.parse::<i32>().ok().filter(|n| *n > 0),
        None => None,
    };

    let candidates: Vec<(i32, String)> = if let Some(id) = forced_id {
        vec![(id, format!("(forced by {DISPLAY_OVERRIDE_ENV})"))]
    } else {
        let activities = run_adb_command(
            None,
            &["-s", serial, "shell", "dumpsys", "activity", "activities"],
            Duration::from_secs(15),
        )
        .await?;
        let focused = parse_focused_display_id(&activities);
        let picked =
            pick_display_candidates_for_hint(&parse_resumed_packages(&activities), hint, focused);
        if picked.is_empty() || picked.first().is_some_and(|(id, _)| *id == 0) {
            return Ok(Vec::new());
        }
        picked
    };

    let display_dump = run_adb_command(
        None,
        &["-s", serial, "shell", "dumpsys", "display"],
        Duration::from_secs(15),
    )
    .await?;
    let phys_map = parse_display_physical_ids(&display_dump);
    let mut resolved = Vec::new();
    for (display_id, package) in &candidates {
        if let Some(&physical_id) = phys_map.get(display_id) {
            resolved.push(AppDisplayTarget {
                display_id: *display_id,
                physical_id,
                package: package.clone(),
            });
        }
    }
    if resolved.is_empty() {
        let first_id = candidates[0].0;
        return Err(HalError::DriverUnavailable(format!(
            "{} runs on Android display {first_id} but it has no physical display id in `dumpsys display`",
            hint.label
        )));
    }
    Ok(resolved)
}

/// Resolves the highest-priority non-default virtual display that hosts the app described by `hint`.
pub async fn resolve_app_display(
    serial: &str,
    hint: &AppDisplayHint,
) -> Result<Option<AppDisplayTarget>, HalError> {
    Ok(resolve_app_display_candidates(serial, hint)
        .await?
        .into_iter()
        .next())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Abbreviated real `dumpsys activity activities` from MuMu 12 (Android 15), FGO on display 2.
    const ACTIVITIES: &str = "\
ACTIVITY MANAGER ACTIVITIES (dumpsys activity activities)
  mFocusedDisplayId=3
  Display #3 (activities from top to bottom):
    topResumedActivity=ActivityRecord{219704569 u0 jp.boi.mementomori.android/ortega.custom.activity.OrtegaUnityActivity t43}
    Task{abc #43 type=standard A=10042:jp.boi.mementomori.android}
  Display #0 (activities from top to bottom):
      topResumedActivity=ActivityRecord{118985844 u0 app.lawnchair/.LawnchairLauncher t2}
  Display #2 (activities from top to bottom):
    topResumedActivity=ActivityRecord{82671976 u0 com.bilibili.fatego/.UnityPlayerNativeActivity t42}
    mResumedActivity: ActivityRecord{82671976 u0 com.bilibili.fatego/.UnityPlayerNativeActivity t42}
  Display #4 (activities from top to bottom):
";

    /// Abbreviated real `dumpsys display`: logical ids (0/2/3/5) are NOT the physical numbering.
    const DISPLAYS: &str = "\
  Logical Displays: size=4
  Display 0:
    mDisplayId=0
    mPrimaryDisplayDevice=内置屏幕(local:4619827523119800320)
  Display 2:
    mDisplayId=2
    mPrimaryDisplayDevice=mumuscreen001(local:4619827767814508545)
  Display 3:
    mPrimaryDisplayDevice=mumuscreen002(local:4619826888814064386)
  Display 5:
    mPrimaryDisplayDevice=mumuscreen004(local:4619826948029188612)
Display Power Controllers: size=4
";

    #[test]
    fn parses_foreground_package_per_display() {
        let tops = parse_resumed_packages(ACTIVITIES);
        assert_eq!(
            tops,
            vec![
                (3, "jp.boi.mementomori.android".to_owned()),
                (0, "app.lawnchair".to_owned()),
                (2, "com.bilibili.fatego".to_owned()),
            ]
        );
    }

    #[test]
    fn picks_fgo_and_memento_mori_displays_independently() {
        let tops = parse_resumed_packages(ACTIVITIES);
        assert_eq!(
            pick_display_for_hint(&tops, &AppDisplayHint::FGO).map(|(id, _)| id),
            Some(2)
        );
        assert_eq!(
            pick_display_for_hint(&tops, &AppDisplayHint::MEMENTO_MORI).map(|(id, _)| id),
            Some(3)
        );
        let none = [(0, "app.lawnchair".to_owned())];
        assert!(pick_display_for_hint(&none, &AppDisplayHint::FGO).is_none());
    }

    #[test]
    fn main_display_wins_when_app_is_on_display_zero() {
        let tops = vec![
            (2, "com.bilibili.fatego".to_owned()),
            (0, "com.aniplex.fategrandorder".to_owned()),
        ];
        assert_eq!(
            pick_display_for_hint(&tops, &AppDisplayHint::FGO).map(|(id, _)| id),
            Some(0)
        );
    }

    #[test]
    fn maps_logical_display_to_distinct_physical_id() {
        let map = parse_display_physical_ids(DISPLAYS);
        assert_eq!(map.get(&2), Some(&4619827767814508545));
        assert_eq!(map.get(&3), Some(&4619826888814064386));
        assert_eq!(map.get(&5), Some(&4619826948029188612));
        assert_eq!(map.get(&0), Some(&4619827523119800320));
        // Display 1/4 do not exist: never guessed from numbering.
        assert!(!map.contains_key(&1));
        assert!(!map.contains_key(&4));
    }

    #[test]
    fn ignores_resumed_lines_before_any_display_header() {
        let dump = "topResumedActivity=ActivityRecord{1 u0 com.bilibili.fatego/.A t1}\n";
        assert!(parse_resumed_packages(dump).is_empty());
    }

    #[test]
    fn prefers_focused_virtual_display_when_game_runs_on_multiple_displays() {
        let tops = vec![
            (3, "jp.boi.mementomori.android".to_owned()),
            (5, "jp.boi.mementomori.android".to_owned()),
        ];
        assert_eq!(parse_focused_display_id(ACTIVITIES), Some(3));
        assert_eq!(
            parse_focused_display_id("  mTopFocusedDisplayId=5\n  mFocusedDisplayId=3\n"),
            Some(5)
        );
        assert_eq!(
            pick_display_candidates_for_hint(&tops, &AppDisplayHint::MEMENTO_MORI, Some(5))
                .into_iter()
                .map(|(id, _)| id)
                .collect::<Vec<_>>(),
            vec![5, 3]
        );
        assert_eq!(
            pick_display_for_hint_with_focus(&tops, &AppDisplayHint::MEMENTO_MORI, Some(5))
                .map(|(id, _)| id),
            Some(5)
        );
        // Unrelated focused display (e.g. FGO on display 2) falls back to smallest matching id
        assert_eq!(
            pick_display_for_hint_with_focus(&tops, &AppDisplayHint::MEMENTO_MORI, Some(2))
                .map(|(id, _)| id),
            Some(3)
        );
        // Princess Connect! Re:Dive TW package matches PCR_TW hint
        let pcr_tops = vec![
            (0, "app.lawnchair".to_owned()),
            (4, "tw.sonet.princessconnect".to_owned()),
        ];
        assert_eq!(
            pick_display_for_hint(&pcr_tops, &AppDisplayHint::PCR_TW).map(|(id, _)| id),
            Some(4)
        );
    }
}
