mod adb_client;
mod agent_assets;
pub mod command_catalog;
pub mod command_runner;
mod discovery;
mod fallback;
mod logcat;
mod session;

pub use adb_client::host_version;
pub use command_catalog::{
    AdbCategory, AdbCommandSpec, CommandOutputMode, DangerLevel, FEATURED_COMMAND_IDS, ParamKind,
    ParamSpec, TargetScope, all_commands, build_command_args, default_params_for,
    featured_commands, find_command, format_command_preview, is_raw_command_destructive,
    parse_raw_adb_input, raw_command_refreshes_devices, split_shell_tokens, strip_leading_serial,
};
pub use command_runner::{
    AdbCommandHandle, AdbRunEvent, OutputLine, OutputStreamKind,
    open_interactive_shell_in_terminal, spawn_adb_binary_capture, spawn_adb_command,
};
pub use discovery::{
    AdbHealthReport, DeviceInfo, ProcessInfo, adb_binary, check_adb_health,
    connect_wireless_device, list_devices, list_processes, restart_adb_server, run_adb,
    set_custom_adb_path, validate_wireless_endpoint, watch_device_changes,
};
pub use logcat::{AdbLogEntry, LogLevel, LogcatWatcher, extract_stack_fqcn};
pub use session::{
    ConnectionMode, InspectorSession, ProbeHandshake, SessionEvent, check_probe_mismatch,
};
