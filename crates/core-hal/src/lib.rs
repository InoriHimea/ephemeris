//! Ephemeris Hardware Abstraction Layer (`core-hal`).
//!
//! Provides:
//! - Unified async `DeviceDriver` & `DeviceEnumerator` traits (`T1-03`)
//! - `16:9` viewport auto-calibrator for `16:9`, `20:9`, `21:9`, and `4:3` displays (`T1-04`)
//! - Deterministic `Driver::MockReplay` for Linux CI regression testing (`T1-05`)
//! - `Driver::MuMu12`, `Driver::LDPlayer9`, and `Driver::AndroidDirect` adapters

pub mod android_direct;
pub mod app_display;
pub mod driver;
pub mod ldplayer9;
pub mod mock_replay;
pub mod mumu12;
pub mod viewport;

pub use android_direct::{
    adb_connect_wireless, adb_disconnect_wireless, adb_enable_tcpip, adb_kill_server,
    adb_list_mdns_services, adb_mdns_check, adb_pair_wireless, adb_resolved_binary_path,
    adb_server_is_running, adb_start_server, encode_scrcpy_touch_event, is_emulator_adb_serial,
    is_wireless_adb_serial, parse_adb_devices_long, parse_adb_mdns_services, parse_android_wifi_ip,
    run_adb_command, select_physical_usb_serial, strip_to_png_signature, AdbDeviceEntry,
    AdbMdnsService, AdbTcpipResult, AndroidDirectDriver, AndroidDirectEnumerator,
};
pub use app_display::{
    parse_display_physical_ids, parse_resumed_packages, pick_display_for_hint, resolve_app_display,
    AppDisplayHint, AppDisplayTarget, DISPLAY_OVERRIDE_ENV,
};
pub use driver::{
    open_live_driver, open_live_driver_for, resolve_device_adb_serial, CompositeEnumerator,
    DeviceDriver, DeviceEnumerator, DeviceInfo, DriverCapabilities, DriverKind, HalError,
    OpenedLiveDriver, PolylineDragOptions, RgbaFrame, SwipeOptions,
};
pub use ldplayer9::{parse_ldconsole_list2, LdInstanceRow, LdPlayer9Driver, LdPlayer9Enumerator};
pub use mock_replay::{
    decode_png_bytes_to_rgba, decode_png_to_rgba, encode_rgba_to_png, MockReplayDriver,
    MockReplayEnumerator, RecordedInput, ReplayScenarioConfig,
};
pub use mumu12::{
    parse_mumu_manager_info, AppDisplayBinding, MuMu12Config, MuMu12Driver, MuMu12Enumerator,
    MuMuInstanceInfo,
};
pub use viewport::{CalibrationResult, ViewportCalibrator, ViewportLayout};
