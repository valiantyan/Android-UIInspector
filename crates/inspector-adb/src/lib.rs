mod adb_client;
mod agent_assets;
pub mod command_catalog;
pub mod command_runner;
mod command_runner_socket;
mod device_registry;
mod discovery;
mod fallback;
mod logcat;
mod probe_deploy;
mod session;
mod shell_helper;
mod transport_v1;
mod transport_v2;

use std::sync::Arc;

/// Lightweight producer-side wakeup callback invoked immediately after enqueuing an event
/// into an `mpsc` channel, eliminating extra forwarding OS threads in desktop event loops.
pub type WakeCallback = Arc<dyn Fn() + Send + Sync>;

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
pub use device_registry::{DeviceRegistry, DeviceRegistryConfig, DeviceRegistryEvent};
pub use discovery::{
    AdbHealthReport, DeviceInfo, ProcessInfo, adb_binary, check_adb_health, check_adb_health_at,
    connect_wireless_device, list_devices, list_processes, restart_adb_server, run_adb,
    set_custom_adb_path, validate_wireless_endpoint, watch_device_changes,
    watch_device_changes_with_wake,
};
pub use logcat::{AdbLogEntry, LogLevel, LogcatWatcher, extract_stack_fqcn};
pub use probe_deploy::{PrepushOutcome, prepush_probe_for_device};
pub use session::{
    AttachPhaseBreakdown, ConnectionMode, InspectorSession, ProbeHandshake, SessionEvent,
    check_probe_mismatch,
};
pub use shell_helper::ShellSnapshotTelemetry;
pub use transport_v2::{NodePropsHandle, ProgressiveSnapshot, ScreenshotUpdate};

#[doc(hidden)]
pub use transport_v2::MuxClient;
