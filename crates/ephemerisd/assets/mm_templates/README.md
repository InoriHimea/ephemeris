# MementoMori button-label templates

Crops of real `1920x1080` MuMu 12 frames (zh-TW client, 2026-12-21) used by
`crates/ephemerisd/src/mm_templates.rs`. They are matched on **local contrast** (label strokes only,
see `core_vision::GlyphTemplate`), so the stone/gold backdrop of a button does not count.

| file | label | taken from (centre, size) |
|---|---|---|
| `sweep.png` | 掃蕩 | tower page, floor selected (1630,894) 120x56 |
| `challenge.png` | 挑戰 | same page (1320,894) 120x56 |
| `claim_all.png` | 全部領取 | gift box (1638,866) 220x60 |
| `claim_gift_all.png` | 全部領取/贈送 | friends (1686,896) 240x56 (red-dot corner cropped off) |
| `claim_row.png` | 領取 | missions, first row (1623,378) 120x56 |
| `fast_battle.png` | 高速戰鬥 (dialog button) | fast-battle dialog (1116,822) 200x56 |
| `cancel.png` | 取消 | same dialog (805,822) 120x56 |
| `close.png` | 關閉 | gift box bottom (959,960) 120x56 |
| `start_battle.png` | 戰鬥開始 | formation dialog (1638,962) 200x56 |
| `need.png` | 需要 (cost row label) | fast-battle dialog (668,620) 90x46 |
| `zero.png` | `0` of `需要 0` | same dialog (731,620) 34x46 |
| `battle_skip.png` | ▶▶\| battle skip icon | user screenshot rescaled to 1080p (1648,1001) 72x44 |

Live score matrix (25 frames): a template scores 0.63-1.00 where its label is on screen and at most
0.48 elsewhere; thresholds live next to the `include_bytes!` list.

Re-capture a template when the game's UI font or button style changes: crop the label (not the
whole button) from a normalised 1920x1080 frame, keep the crop centred on the label, and re-run
the matrix against several frames before lowering a threshold.
