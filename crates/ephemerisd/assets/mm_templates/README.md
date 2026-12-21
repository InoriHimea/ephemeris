# MementoMori button-label templates

Crops of real `1920x1080` MuMu 12 frames (zh-TW client, 2026-12-21) used by
`crates/ephemerisd/src/mm_templates.rs`. They are matched on **local contrast** (label strokes only,
see `core_vision::GlyphTemplate`), so the stone/gold backdrop of a button does not count.

| file | label | taken from (centre, size) |
|---|---|---|
| `sweep.png` | 掃蕩 | tower page, floor selected (1630,894) 120x56 |
| `arena_challenge.png` | 挑戰 (arena list, small dark button) | arena page, bottom row (1640,852) 100x60 |
| `claim_all.png` | 全部領取 (gift box, light button) | gift box (1638,866) 220x60 |
| `claim_fountain.png` | 全部領取 (fountain, gold button) | fountain (1630,894) 220x60 |
| `claim_gift_all.png` | 全部領取/贈送 | friends (1686,896) 240x56 (red-dot corner cropped off) |
| `claim_row.png` | 領取 | missions, first row (1623,378) 120x56 |
| `fast_battle.png` | 高速戰鬥 (dialog button) | fast-battle dialog (1116,822) 200x56 |
| `cancel.png` | 取消 | same dialog (805,822) 120x56 |
| `close.png` | 關閉 | gift box bottom (959,960) 120x56 |
| `start_battle.png` | 戰鬥開始 | formation dialog (1638,962) 200x56, **from the user's screenshot, never seen live** |
| `need.png` | 需要 (cost row label) | fast-battle dialog (668,620) 90x46 |
| `zero.png` | `0` of `需要 0` | same dialog (731,620) 34x46 |
| `battle_skip.png` | ▶▶\| battle skip icon | user screenshot rescaled to 1080p (1648,1001) 72x44, **never seen live** |

Live score matrix (36 real frames, matcher that drops the label crop's border strip, see
`core_vision::GlyphTemplate`): a template scores 0.95-1.00 where its label is on screen and at most
0.40 on a page whose button carries a different label. Two pairs are close and must stay on their own
pages: the gift box's `全部領取` scores 0.61 under the fountain's template, and `全部領取/贈送`
scores 0.67 under the missions `領取` template (the latter is a substring of the former). Each
button is searched only on the page it belongs to, so these never meet. Thresholds live next to the
`include_bytes!` list.

The tower's `挑戰` has no template: it is a light, large button whose label the arena's dark `挑戰`
does not match (0.25), and nothing in the flow taps it. Without a `掃蕩` on screen the tower stage
skips the sweep, so a missing cleared-floor selection never starts a battle.

`start_battle` and `battle_skip` are the only templates not cut from frames captured by this tool:
the formation dialog and the battle screen are only reachable by tapping `挑戰` (a battle), which the
calibration did not do. Their scores on a live frame are unknown until the first real run. What is
known: `戰鬥開始` shares `戰鬥` with the fast-battle dialog's `高速戰鬥` and scores 0.61 there, and the
skip icon scores up to 0.46 on page decoration, so their thresholds are 0.70 and 0.60.

Re-capture a template when the game's UI font or button style changes: crop the label (not the
whole button) from a normalised 1920x1080 frame, keep the crop centred on the label, and re-run
the matrix against several frames before lowering a threshold.
